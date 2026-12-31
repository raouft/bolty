use std::time::Duration;
use tokio::sync::Mutex;

use bolty_rt::{Instant, sleep};

/// Gmail quota units per API method.
pub mod cost {
    pub const THREADS_GET: u32 = 10;
    pub const MESSAGES_GET: u32 = 5;
    pub const LIST: u32 = 5;
    pub const MODIFY: u32 = 5;
    pub const SEND: u32 = 100;
    pub const DRAFT_WRITE: u32 = 10;
    pub const OTHER: u32 = 5;
}

/// Async token bucket; share one `Arc` per Google user.
#[derive(Debug)]
pub struct RateLimiter {
    units_per_sec: f64,
    burst: f64,
    state: Mutex<State>,
}

#[derive(Debug)]
struct State {
    available: f64,
    updated: Instant,
}

impl RateLimiter {
    pub const DEFAULT_UNITS_PER_SEC: u32 = 150;
    pub const DEFAULT_BURST: u32 = 250;

    pub fn new(units_per_sec: u32, burst: u32) -> Self {
        let burst = f64::from(burst.max(1));
        Self {
            units_per_sec: f64::from(units_per_sec.max(1)),
            burst,
            state: Mutex::new(State {
                available: burst,
                updated: Instant::now(),
            }),
        }
    }

    /// Waits until `units` are available (clamped to the burst size). Waiters are served FIFO.
    pub async fn acquire(&self, units: u32) {
        let need = f64::from(units).min(self.burst);
        if need <= 0.0 {
            return;
        }
        let mut state = self.state.lock().await;
        loop {
            let now = Instant::now();
            let elapsed = now.duration_since(state.updated).as_secs_f64();
            state.available = (state.available + elapsed * self.units_per_sec).min(self.burst);
            state.updated = now;
            if state.available >= need {
                state.available -= need;
                return;
            }
            let wait = (need - state.available) / self.units_per_sec;
            sleep(Duration::from_secs_f64(wait).max(Duration::from_millis(1))).await;
        }
    }
}

impl Default for RateLimiter {
    fn default() -> Self {
        Self::new(Self::DEFAULT_UNITS_PER_SEC, Self::DEFAULT_BURST)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn waits_for_refill_after_burst() {
        let limiter = RateLimiter::new(100, 200);
        let start = Instant::now();
        limiter.acquire(200).await;
        assert!(start.elapsed() < Duration::from_millis(5));
        limiter.acquire(100).await;
        let elapsed = start.elapsed();
        assert!(
            elapsed >= Duration::from_millis(990) && elapsed < Duration::from_millis(1100),
            "{elapsed:?}"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn oversized_request_is_clamped() {
        let limiter = RateLimiter::new(100, 50);
        limiter.acquire(10_000).await;
    }
}
