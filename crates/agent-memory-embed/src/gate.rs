//! Lets one caller at a time work on a model, so that a server with two cores never thrashes.

use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

#[derive(Default)]
pub(crate) struct Gate {
    busy: Mutex<bool>,
    freed: Condvar,
}

/// The model is this caller's until this is dropped.
pub(crate) struct Entered<'a>(&'a Gate);

impl Drop for Entered<'_> {
    fn drop(&mut self) {
        *self.0.busy.lock().unwrap_or_else(|e| e.into_inner()) = false;
        self.0.freed.notify_one();
    }
}

impl Gate {
    /// `None`: another caller was in for `max_wait`. Without a `max_wait` this waits for as long as it takes.
    pub(crate) fn enter(&self, max_wait: Option<Duration>) -> Option<Entered<'_>> {
        let deadline = max_wait.map(|wait| Instant::now() + wait);
        let mut busy = self.busy.lock().unwrap_or_else(|e| e.into_inner());
        while *busy {
            busy = match deadline {
                None => self.freed.wait(busy).unwrap_or_else(|e| e.into_inner()),
                Some(deadline) => {
                    let left = deadline.checked_duration_since(Instant::now()).filter(|left| !left.is_zero())?;
                    self.freed.wait_timeout(busy, left).unwrap_or_else(|e| e.into_inner()).0
                }
            };
        }
        *busy = true;
        Some(Entered(self))
    }
}
