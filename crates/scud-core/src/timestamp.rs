use std::{
    fmt,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};

/// A moment in UTC, to the second, such as `2026-12-22T13:07:00Z`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Timestamp(String);

impl From<SystemTime> for Timestamp {
    /// Times before 1970 become 1970. No package list or observation is that old.
    fn from(time: SystemTime) -> Self {
        let seconds = time
            .duration_since(UNIX_EPOCH)
            .unwrap_or(Duration::ZERO)
            .as_secs();
        let (days, second) = (seconds / 86_400, seconds % 86_400);
        // Counts from 0000-03-01, so that a leap day is the last day of its year.
        // https://howardhinnant.github.io/date_algorithms.html#civil_from_days
        let days = days + 719_468;
        let (era, day_of_era) = (days / 146_097, days % 146_097);
        let year_of_era =
            (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
        let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
        let shifted_month = (5 * day_of_year + 2) / 153;
        let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
        let month = (shifted_month + 2) % 12 + 1;
        let year = era * 400 + year_of_era + u64::from(month <= 2);
        Self(format!(
            "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
            second / 3_600,
            second / 60 % 60,
            second % 60
        ))
    }
}

impl Timestamp {
    /// How long this is after `earlier`. `None` if it is before, or if one of them is no moment.
    pub fn seconds_since(&self, earlier: &Self) -> Option<u64> {
        self.seconds()?.checked_sub(earlier.seconds()?)
    }

    /// Reads a moment with its distance from UTC, such as `2026-12-22T14:07:00+0100`.
    pub fn with_offset(text: &str) -> Option<Self> {
        let (local, offset) = text.split_at_checked(text.len().checked_sub(5)?)?;
        let is_east = offset.starts_with('+');
        let digits = offset.strip_prefix(['+', '-'])?;
        let digits: u64 = digits.parse().ok()?;
        let offset = digits / 100 * 3_600 + digits % 100 * 60;
        let local = Self(format!("{local}Z")).seconds()?;
        let seconds = match is_east {
            true => local.checked_sub(offset)?,
            false => local.checked_add(offset)?,
        };
        UNIX_EPOCH
            .checked_add(Duration::from_secs(seconds))
            .map(Self::from)
    }

    fn seconds(&self) -> Option<u64> {
        let mut parts = self.0.strip_suffix('Z')?.split(['-', 'T', ':']);
        let mut next = || parts.next()?.parse::<u64>().ok();
        let (year, month, day) = (next()?, next()?, next()?);
        let (hour, minute, second) = (next()?, next()?, next()?);
        // The inverse of the way above: the year begins in March.
        let year = year.checked_sub(u64::from(month <= 2))?;
        let day_of_year = (153 * ((month + 9) % 12) + 2) / 5 + day.checked_sub(1)?;
        let days = 365 * year + year / 4 - year / 100 + year / 400 + day_of_year;
        Some(days.checked_sub(719_468)? * 86_400 + hour * 3_600 + minute * 60 + second)
    }
}

impl fmt::Display for Timestamp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moments_are_written_in_utc() {
        // Expected values from `date --utc --date=@<seconds> +%FT%TZ`.
        for (seconds, text) in [
            (0, "1970-01-01T00:00:00Z"),
            (951_782_399, "2000-02-28T23:59:59Z"),
            (951_782_400, "2000-02-29T00:00:00Z"),
            (951_868_800, "2000-03-01T00:00:00Z"),
            (1_798_675_199, "2026-12-30T23:59:59Z"),
            (1_798_761_600, "2027-01-01T00:00:00Z"),
            (4_107_542_400, "2100-03-01T00:00:00Z"),
        ] {
            let moment = UNIX_EPOCH + Duration::from_secs(seconds);
            assert_eq!(Timestamp::from(moment).to_string(), text);
            let start = Timestamp::from(UNIX_EPOCH);
            assert_eq!(
                Timestamp(text.to_owned()).seconds_since(&start),
                Some(seconds)
            );
        }
        for (text, expected) in [
            ("2026-12-22T14:07:00+0100", Some("2026-12-22T13:07:00Z")),
            ("2026-12-22T21:37:09-0330", Some("2026-12-23T01:07:09Z")),
            ("2026-12-22T13:07:00+0000", Some("2026-12-22T13:07:00Z")),
            ("2026-12-22T13:07:00Z", None),
            ("2026-12-22 13:07", None),
            ("é+100", None),
            ("", None),
        ] {
            let found = Timestamp::with_offset(text).map(|moment| moment.to_string());
            assert_eq!(found.as_deref(), expected, "{text:?}");
        }
        let [early, late] = [0, 9].map(|s| Timestamp::from(UNIX_EPOCH + Duration::from_secs(s)));
        assert_eq!(early.seconds_since(&late), None);
        assert_eq!(late.seconds_since(&Timestamp("yesterday".to_owned())), None);
    }
}
