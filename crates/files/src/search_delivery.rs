//! A single active search per frame, with one response in flight to its UI thread.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

pub(crate) struct Delivery<T> {
    state: Mutex<State<T>>,
    changed: Condvar,
}

struct State<T> {
    ticket: u64,
    response: Option<T>,
}

impl<T> Default for Delivery<T> {
    fn default() -> Self {
        Self {
            state: Mutex::new(State {
                ticket: 0,
                response: None,
            }),
            changed: Condvar::new(),
        }
    }
}

impl<T> Delivery<T> {
    pub fn cancel(&self) -> u64 {
        let mut state = self.state.lock().unwrap();
        state.ticket = state.ticket.wrapping_add(1);
        state.response = None;
        self.changed.notify_all();
        state.ticket
    }

    pub fn active(&self, ticket: u64) -> bool {
        self.state.lock().unwrap().ticket == ticket
    }

    /// Wakes waiters watching external completion state alongside `ticket`.
    #[cfg(any(target_os = "windows", test))]
    pub fn notify(&self) {
        let _guard = self.state.lock().unwrap();
        self.changed.notify_all();
    }

    /// Waits up to `duration` while `ticket` stays active; returns whether it is still active.
    #[cfg(any(target_os = "windows", test))]
    pub fn wait_active_for(&self, ticket: u64, duration: Duration) -> bool {
        let deadline = Instant::now() + duration;
        let mut state = self.state.lock().unwrap();
        while state.ticket == ticket {
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                return true;
            };
            if remaining.is_zero() {
                return true;
            }
            let (next, timeout) = self.changed.wait_timeout(state, remaining).unwrap();
            state = next;
            if timeout.timed_out() {
                return state.ticket == ticket;
            }
        }
        false
    }

    /// Blocks until `ready` becomes true or `ticket` is cancelled; returns whether `ticket` is
    /// still active. Callers must set `ready` before calling [`Self::notify`].
    #[cfg(any(target_os = "windows", test))]
    pub fn wait_while_active(&self, ticket: u64, ready: &AtomicBool) -> bool {
        let state = self.state.lock().unwrap();
        let state = self
            .changed
            .wait_while(state, |state| {
                state.ticket == ticket && !ready.load(Ordering::Acquire)
            })
            .unwrap();
        state.ticket == ticket
    }

    pub fn post(&self, ticket: u64, value: T, notify: impl FnOnce() -> bool) -> bool {
        let state = self.state.lock().unwrap();
        let mut state = self
            .changed
            .wait_while(state, |state| {
                state.ticket == ticket && state.response.is_some()
            })
            .unwrap();
        if state.ticket != ticket {
            return false;
        }
        // Keep notification and delivery in the same critical section as invalidation.
        if notify() {
            state.response = Some(value);
            true
        } else {
            false
        }
    }

    pub fn take(&self) -> Option<T> {
        let result = self.state.lock().unwrap().response.take();
        self.changed.notify_all();
        result
    }
}

#[cfg(test)]
mod tests {
    use super::Delivery;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc;
    use std::thread;
    use std::time::{Duration, Instant};

    #[test]
    fn leaving_releases_a_blocked_provider_and_drops_its_pages() {
        let delivery = Delivery::default();
        let ticket = delivery.cancel();
        assert!(delivery.post(ticket, "visible", || true));
        let (started, wait) = mpsc::channel();
        thread::scope(|threads| {
            let task = threads.spawn(|| {
                started.send(()).unwrap();
                delivery.post(ticket, "stale", || panic!("stale page posted"))
            });
            wait.recv().unwrap();
            let next = delivery.cancel();
            assert!(!task.join().unwrap());
            assert!(!delivery.active(ticket));
            assert_eq!(delivery.take(), None);
            assert!(delivery.post(next, "fresh", || true));
            assert_eq!(delivery.take(), Some("fresh"));
        });
    }

    #[test]
    fn cancel_wakes_debounce_and_async_wait_immediately() {
        let delivery = Delivery::<()>::default();
        let ticket = delivery.cancel();
        let started = Instant::now();
        thread::scope(|threads| {
            let waiter = threads.spawn(|| delivery.wait_active_for(ticket, Duration::from_secs(5)));
            thread::sleep(Duration::from_millis(10));
            delivery.cancel();
            assert!(!waiter.join().unwrap());
        });
        assert!(started.elapsed() < Duration::from_secs(1));

        let ticket = delivery.cancel();
        let ready = AtomicBool::new(false);
        thread::scope(|threads| {
            let waiter = threads.spawn(|| delivery.wait_while_active(ticket, &ready));
            thread::sleep(Duration::from_millis(10));
            ready.store(true, Ordering::Release);
            delivery.notify();
            assert!(waiter.join().unwrap());
        });
    }
}
