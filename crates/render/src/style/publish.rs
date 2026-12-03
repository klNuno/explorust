//! Sampling Windows' state and publishing it, as one step. Two UI threads that each sample the
//! theme, palette and power state, then take the state lock to publish, could publish in the
//! reverse order of their samples: an old palette sampled first, published last, would stay.
//! The gate runs sample, publish and what follows (a bind registering its window) with no other
//! refresh in between, so the last sample is always the one published.

use std::sync::Mutex;

pub struct Gate(Mutex<()>);

impl Gate {
    pub const fn new() -> Gate {
        Gate(Mutex::new(()))
    }

    /// Samples, publishes the sample, then runs `then` with it, as one step.
    pub fn refresh<T: Copy, R>(&self, sample: impl FnOnce() -> T, publish: impl FnOnce(T), then: impl FnOnce(T) -> R) -> R {
        let _gate = self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let value = sample();
        publish(value);
        then(value)
    }
}

impl Default for Gate {
    fn default() -> Gate {
        Gate::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::{Arc, Barrier};
    use std::time::{Duration, Instant};

    #[test]
    fn a_sample_taken_before_another_refresh_is_never_published_after_it() {
        // The palette changes from 1 to 2 while thread A is sampling: A read 1, B reads 2.
        let gate = Arc::new(Gate::new());
        let published = Arc::new(Mutex::new(0u32));
        let palette = Arc::new(AtomicU32::new(1));
        let sampling = Arc::new(Barrier::new(2));
        let a = {
            let (gate, published, palette, sampling) = (gate.clone(), published.clone(), palette.clone(), sampling.clone());
            std::thread::spawn(move || {
                gate.refresh(
                    || {
                        let seen = palette.load(Ordering::SeqCst);
                        sampling.wait();
                        // A is slow to reach the state lock: B may run its whole refresh now.
                        let until = Instant::now() + Duration::from_millis(200);
                        while palette.load(Ordering::SeqCst) != 3 && Instant::now() < until {
                            std::thread::yield_now();
                        }
                        seen
                    },
                    |v| *published.lock().unwrap() = v,
                    |v| v,
                )
            })
        };
        sampling.wait();
        palette.store(2, Ordering::SeqCst);
        let b = gate.refresh(|| palette.load(Ordering::SeqCst), |v| *published.lock().unwrap() = v, |v| v);
        // Lets A go on if B ran first.
        palette.store(3, Ordering::SeqCst);
        let a = a.join().unwrap();
        assert_eq!((a, b), (1, 2));
        assert_eq!(*published.lock().unwrap(), b, "the last sample is the one published");
    }
}
