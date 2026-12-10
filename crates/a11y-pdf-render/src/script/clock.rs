//! The clock behind the scripts' time limit ([`super::ScriptOptions::clock`]).

use std::time::Duration;

/// The default clock: time since the first call, from `std::time::Instant`.
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
pub fn monotonic() -> Duration {
    use std::sync::OnceLock;
    use std::time::Instant;

    static ORIGIN: OnceLock<Instant> = OnceLock::new();
    ORIGIN.get_or_init(Instant::now).elapsed()
}

/// The default clock on `wasm32-unknown-unknown`, which has no clock (and where
/// `std::time::Instant` panics): it counts work instead of time. Each reading advances
/// it by [`WORK_STEP`]; the engine reads it every few thousand JavaScript operations,
/// so the time limit becomes a deterministic budget of operations (the default 5 s
/// allows some hundreds of millions). Embedders with a clock set
/// [`super::ScriptOptions::clock`] to it to limit wall time instead.
#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
pub fn monotonic() -> Duration {
    use std::sync::atomic::{AtomicU64, Ordering};

    static READINGS: AtomicU64 = AtomicU64::new(0);
    WORK_STEP
        * READINGS
            .fetch_add(1, Ordering::Relaxed)
            .min(u64::from(u32::MAX)) as u32
}

/// How much the work-counting clock advances at each reading.
#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
pub const WORK_STEP: Duration = Duration::from_micros(100);
