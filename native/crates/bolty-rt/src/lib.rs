//! Spawning and timers that work on tokio (native) and on the browser event loop (wasm32).
//! wasm32 is single-threaded, so `Send` bounds relax to nothing there.

use std::future::Future;

use futures::future::{AbortHandle, Abortable};

#[cfg(not(target_arch = "wasm32"))]
pub use tokio::time::{Instant, Interval, error::Elapsed, interval, sleep, timeout};
#[cfg(target_arch = "wasm32")]
pub use wasm_time::{Elapsed, Instant, Interval, interval, sleep, timeout};

/// One `setTimeout` per sleep. wasmtimer's shared timer loop could stop rescheduling under
/// load, leaving sleeps and timeouts tens of seconds late.
#[cfg(target_arch = "wasm32")]
mod wasm_time {
    use std::future::Future;
    use std::time::Duration;

    use futures::future::{Either, select};

    pub use web_time::Instant;

    pub async fn sleep(duration: Duration) {
        gloo_timers::future::sleep(duration).await;
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct Elapsed;

    impl std::fmt::Display for Elapsed {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("deadline has elapsed")
        }
    }

    impl std::error::Error for Elapsed {}

    pub async fn timeout<F: Future>(duration: Duration, future: F) -> Result<F::Output, Elapsed> {
        let future = std::pin::pin!(future);
        let timer = std::pin::pin!(sleep(duration));
        match select(future, timer).await {
            Either::Left((output, _)) => Ok(output),
            Either::Right(_) => Err(Elapsed),
        }
    }

    /// Ticks immediately, then every `period` after the previous tick's deadline, like tokio's.
    pub struct Interval {
        period: Duration,
        next: Instant,
    }

    pub fn interval(period: Duration) -> Interval {
        Interval {
            period,
            next: Instant::now(),
        }
    }

    impl Interval {
        pub async fn tick(&mut self) -> Instant {
            let now = Instant::now();
            if self.next > now {
                sleep(self.next - now).await;
            }
            let tick = self.next;
            self.next = (tick + self.period).max(Instant::now());
            tick
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub use futures::future::BoxFuture;
#[cfg(target_arch = "wasm32")]
pub type BoxFuture<'a, T> = futures::future::LocalBoxFuture<'a, T>;

#[cfg(not(target_arch = "wasm32"))]
pub trait MaybeSend: Send {}
#[cfg(not(target_arch = "wasm32"))]
impl<T: Send> MaybeSend for T {}

#[cfg(target_arch = "wasm32")]
pub trait MaybeSend {}
#[cfg(target_arch = "wasm32")]
impl<T> MaybeSend for T {}

/// Handle to a spawned task; dropping it detaches, `abort` cancels at the next await.
pub struct Task(AbortHandle);

impl Task {
    pub fn abort(&self) {
        self.0.abort();
    }
}

pub fn spawn(future: impl Future<Output = ()> + MaybeSend + 'static) -> Task {
    let (handle, registration) = AbortHandle::new_pair();
    let task = async move {
        let _ = Abortable::new(future, registration).await;
    };
    #[cfg(not(target_arch = "wasm32"))]
    tokio::spawn(task);
    #[cfg(target_arch = "wasm32")]
    wasm_bindgen_futures::spawn_local(task);
    Task(handle)
}
