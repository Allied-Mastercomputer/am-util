//! The `Clock` port: what stamps a line, names a run, dates a day, times a step or waits before a retry reads the
//! time through it. [`SystemClock`] is the machine's; [`FixedClock`] stands still (tests, goldens).

use std::fmt::Debug;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::civil::Civil;

/// A source of the current time and of the process id that stamps a line.
pub trait Clock: Debug + Send + Sync {
    /// Time since the unix epoch, with its fraction of a second.
    fn epoch(&self) -> Duration;

    /// Time on a clock that never goes back; only differences mean anything.
    fn monotonic(&self) -> Duration;

    /// The id of the process a line records.
    fn pid(&self) -> u32;

    /// The wall-clock time now, in the machine's time zone.
    fn local(&self) -> Civil;

    /// Waits `d` (a retry's backoff).
    fn sleep(&self, d: Duration);

    /// Whole seconds since the unix epoch.
    fn now(&self) -> i64 {
        i64::try_from(self.epoch().as_secs()).unwrap_or(i64::MAX)
    }

    /// The UTC day now, `YYYY-MM-DD`.
    fn utc_day(&self) -> String {
        Civil::utc(self.now()).date()
    }

    /// The local day now, `YYYY-MM-DD`.
    fn local_day(&self) -> String {
        self.local().date()
    }
}

/// The machine's clock: system time, a monotonic clock counted from its first reading, this process's id, local time.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn epoch(&self) -> Duration {
        SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default()
    }

    fn monotonic(&self) -> Duration {
        // The origin is set once, at the first reading; a fixed point, not state.
        static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
        START.get_or_init(Instant::now).elapsed()
    }

    fn pid(&self) -> u32 {
        std::process::id()
    }

    fn local(&self) -> Civil {
        Civil::local(self.now()).unwrap_or(Civil::EPOCH)
    }

    fn sleep(&self, d: Duration) {
        std::thread::sleep(d);
    }
}

/// A clock that stands still at its fields; its local time is `epoch` read as UTC, so what it stamps does not depend
/// on the machine's time zone, and it never waits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FixedClock {
    /// Time since the unix epoch.
    pub epoch: Duration,
    /// The monotonic reading.
    pub monotonic: Duration,
    /// The process id.
    pub pid: u32,
}

impl Clock for FixedClock {
    fn epoch(&self) -> Duration {
        self.epoch
    }

    fn monotonic(&self) -> Duration {
        self.monotonic
    }

    fn pid(&self) -> u32 {
        self.pid
    }

    fn local(&self) -> Civil {
        Civil::utc(self.now())
    }

    /// Returns at once.
    fn sleep(&self, _d: Duration) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fixed_clock_stands_still_in_utc() {
        let clock = FixedClock {
            epoch: Duration::from_secs_f64(1_795_176_000.5),
            monotonic: Duration::from_secs(7),
            pid: 4242,
        };
        assert_eq!(clock.now(), 1_795_176_000);
        assert_eq!(clock.local().iso(), "2026-11-20T12:00:00");
        assert_eq!((clock.utc_day(), clock.local_day()), ("2026-11-20".to_owned(), "2026-11-20".to_owned()));
        assert_eq!((clock.monotonic(), clock.pid()), (Duration::from_secs(7), 4242));
        assert!((clock.epoch().as_secs_f64() - 1_795_176_000.5).abs() < 1e-6);
    }

    #[test]
    fn the_system_clock_moves_forward() {
        let (a, b) = (SystemClock.monotonic(), SystemClock.monotonic());
        assert!(b >= a);
        assert!(SystemClock.now() > 1_700_000_000);
        assert_eq!(SystemClock.pid(), std::process::id());
    }
}
