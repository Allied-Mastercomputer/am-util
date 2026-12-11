//! Calendar time: a [`Civil`] date and time of day, read as UTC from seconds since the unix epoch or as the
//! machine's local time through libc's `localtime_r` (no time crate needed).

/// A date and a time of day.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Civil {
    /// The year (proleptic Gregorian).
    pub year: i32,
    /// The month, 1–12.
    pub month: u32,
    /// The day of the month, 1–31.
    pub day: u32,
    /// The hour, 0–23.
    pub hour: u32,
    /// The minute, 0–59.
    pub minute: u32,
    /// The second, 0–60.
    pub second: u32,
}

impl Civil {
    /// 1970-01-01 00:00:00, for when a time cannot be read.
    pub const EPOCH: Civil = Civil { year: 1970, month: 1, day: 1, hour: 0, minute: 0, second: 0 };

    /// The UTC time of `secs` since the unix epoch.
    #[must_use]
    #[allow(clippy::cast_sign_loss, clippy::cast_possible_truncation, reason = "rem_euclid of 86,400 fits in u32")]
    pub fn utc(secs: i64) -> Self {
        let rem = secs.rem_euclid(86_400) as u32;
        let (year, month, day) = days_to_date(secs.div_euclid(86_400));
        Civil { year, month, day, hour: rem / 3600, minute: rem % 3600 / 60, second: rem % 60 }
    }

    /// The machine's local time of `secs` since the unix epoch; `None` when libc cannot convert it.
    #[must_use]
    #[allow(clippy::cast_sign_loss, reason = "the tm fields of a converted time are non-negative")]
    pub fn local(secs: i64) -> Option<Self> {
        let t = libc::time_t::try_from(secs).ok()?;
        // SAFETY: an all-zero `tm` is a valid value of this plain C struct
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        // SAFETY: both pointers are valid for the call; localtime_r reads `t` and writes only `tm`
        let ok = unsafe { !libc::localtime_r(&raw const t, &raw mut tm).is_null() };
        ok.then(|| Civil {
            year: tm.tm_year + 1900,
            month: (tm.tm_mon + 1) as u32,
            day: tm.tm_mday as u32,
            hour: tm.tm_hour as u32,
            minute: tm.tm_min as u32,
            second: tm.tm_sec as u32,
        })
    }

    /// `2026-11-20`.
    #[must_use]
    pub fn date(&self) -> String {
        format!("{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }

    /// `2026-11-20T21:43:06`.
    #[must_use]
    pub fn iso(&self) -> String {
        format!("{}T{:02}:{:02}:{:02}", self.date(), self.hour, self.minute, self.second)
    }
}

/// The UTC day of `secs` since the unix epoch, `YYYY-MM-DD`.
#[must_use]
pub fn utc_day(secs: i64) -> String {
    Civil::utc(secs).date()
}

/// Days since 1970-01-01 as (year, month, day) in the proleptic Gregorian calendar (the days-from-civil inverse).
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "calendar arithmetic in range")]
fn days_to_date(days: i64) -> (i32, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = (yoe + era * 400 + i64::from(month <= 2)) as i32;
    (year, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_from_epoch_seconds() {
        assert_eq!(days_to_date(0), (1970, 1, 1));
        assert_eq!(days_to_date(20_777), (2026, 11, 20));
        assert_eq!(days_to_date(-1), (1969, 12, 31));
        assert_eq!(utc_day(951_782_400), "2000-02-29");
        assert_eq!(utc_day(1_795_219_199), "2026-11-20");
        assert_eq!(utc_day(1_795_219_200), "2026-11-21");
    }

    #[test]
    fn utc_time_of_day() {
        assert_eq!(Civil::utc(1_795_176_000).iso(), "2026-11-20T12:00:00");
        assert_eq!(Civil::utc(-1).iso(), "1969-12-31T23:59:59");
    }

    #[test]
    fn formats_pad_every_field() {
        let t = Civil { year: 2026, month: 1, day: 2, hour: 3, minute: 4, second: 5 };
        assert_eq!((t.date(), t.iso()), ("2026-01-02".to_owned(), "2026-01-02T03:04:05".to_owned()));
    }

    #[test]
    fn the_epoch_converts_to_local_time() {
        let t = Civil::local(0).unwrap();
        assert!(t.year == 1970 || t.year == 1969, "{t:?}");
    }
}
