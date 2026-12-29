//! The download speed limit, shared by every download so that together they
//! stay under it, and changeable while they run.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// How long a waiter sleeps at most before looking again, so a new limit, a
/// pause or a cancel is noticed quickly.
const RECHECK: Duration = Duration::from_millis(100);
/// Unused time that may be caught up, to make up for late wake-ups.
const BURST_SECS: f64 = 0.05;

#[derive(Debug, Default)]
pub struct Limiter {
    /// KB/s, 0 = unlimited.
    kbps: AtomicU64,
    bucket: Mutex<Bucket>,
}

#[derive(Debug, Default)]
struct Bucket {
    /// Bytes that may be requested now; negative while the last request is
    /// being paid off.
    tokens: f64,
    /// When `tokens` was last topped up. `None` after a fresh start.
    filled: Option<Instant>,
}

impl Limiter {
    pub fn new(kbps: u64) -> Self {
        let limiter = Self::default();
        limiter.set(kbps);
        limiter
    }

    pub fn kbps(&self) -> u64 {
        self.kbps.load(Ordering::Relaxed)
    }

    /// Change the limit (KB/s, 0 = unlimited). Applies to running downloads.
    pub fn set(&self, kbps: u64) {
        let mut bucket = self.bucket.lock().unwrap();
        // Coming from unlimited, there is no history to average against.
        if self.kbps.swap(kbps, Ordering::Relaxed) == 0 {
            *bucket = Bucket::default();
        }
    }

    /// Claim `bytes` if the limit allows a request now, else how long to
    /// wait before asking again.
    pub fn try_take(&self, bytes: u64) -> Result<(), Duration> {
        self.try_take_at(bytes, Instant::now())
    }

    fn try_take_at(&self, bytes: u64, now: Instant) -> Result<(), Duration> {
        let mut bucket = self.bucket.lock().unwrap();
        let kbps = self.kbps.load(Ordering::Relaxed);
        if kbps == 0 {
            return Ok(());
        }
        let rate = kbps as f64 * 1024.0;
        let elapsed = bucket.filled.map_or(0.0, |at| now.saturating_duration_since(at).as_secs_f64());
        bucket.tokens = (bucket.tokens + elapsed * rate).min(rate * BURST_SECS);
        bucket.filled = Some(now);
        // A piece larger than the burst goes into debt, paid off before the next.
        if bucket.tokens >= 0.0 {
            bucket.tokens -= bytes as f64;
            return Ok(());
        }
        Err(Duration::from_secs_f64(-bucket.tokens / rate).min(RECHECK).max(Duration::from_millis(1)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MB: u64 = 1024 * 1024;

    /// Ask for 1 MB pieces on a simulated clock and count what gets through.
    fn pieces(limiter: &Limiter, from: Instant, secs: u64) -> (u64, Instant) {
        let (mut now, end) = (from, from + Duration::from_secs(secs));
        let mut taken = 0;
        while now < end {
            match limiter.try_take_at(MB, now) {
                Ok(()) => taken += 1,
                Err(wait) => now += wait,
            }
            if limiter.kbps() == 0 {
                break;
            }
        }
        (taken, now)
    }

    #[test]
    fn keeps_to_the_limit() {
        let (taken, _) = pieces(&Limiter::new(2048), Instant::now(), 60);
        assert!((119..=121).contains(&taken), "{taken} MB in 60 s at 2 MB/s");
    }

    #[test]
    fn a_lower_limit_neither_stalls_nor_bursts_mid_download() {
        let limiter = Limiter::new(100 * 1024);
        let (fast, now) = pieces(&limiter, Instant::now(), 60);
        assert!(fast >= 5900, "{fast}");
        // A game starts: 1 MB/s from here, whatever was downloaded before.
        limiter.set(1024);
        let (slow, now) = pieces(&limiter, now, 10);
        assert!((9..=11).contains(&slow), "{slow}");
        // The game exits: full speed again, with nothing saved up to burst.
        limiter.set(100 * 1024);
        let (again, _) = pieces(&limiter, now, 1);
        assert!((95..=110).contains(&again), "{again}");
    }

    #[test]
    fn idle_time_is_not_saved_up() {
        let limiter = Limiter::new(1024);
        let start = Instant::now();
        assert!(limiter.try_take_at(MB, start).is_ok());
        let later = start + Duration::from_secs(3600);
        assert!(limiter.try_take_at(MB, later).is_ok());
        assert!(limiter.try_take_at(MB, later).is_err());
    }

    #[test]
    fn lifting_the_limit_releases_waiters() {
        let limiter = Limiter::new(1);
        let now = Instant::now();
        assert!(limiter.try_take_at(MB, now).is_ok());
        assert_eq!(limiter.try_take_at(MB, now), Err(RECHECK));
        limiter.set(0);
        assert!(limiter.try_take_at(MB, now).is_ok());
    }
}
