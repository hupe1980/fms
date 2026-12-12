//! The calendar the Festlegung is written in.

use jiff::Timestamp;
use jiff::civil::Date;
use jiff::tz::TimeZone;

/// Europe/Berlin — days, months and the publication period are local German time.
///
/// Compiled in from the IANA database at build time: there is no runtime lookup that could
/// fail, so no German day is ever counted in UTC.
#[must_use]
pub fn berlin() -> TimeZone {
    jiff::tz::get!("Europe/Berlin")
}

/// The local date of an instant.
#[must_use]
pub fn local_date(t: Timestamp) -> Date {
    t.to_zoned_datetime(berlin()).date()
}

/// How long a measure's documentation is kept: BK6-22-300 Anlage 1 Ziff. 7.3, two years.
pub const RETENTION_YEARS: i16 = 2;

/// The last German day a measure that ended at `ended` must be kept (Ziff. 7.3): the Berlin
/// date of its end, two years on. One function for the documentation and for erasure, so the
/// two can never disagree.
#[must_use]
pub fn keep_until(ended: Timestamp) -> Date {
    use jiff::ToSpan;
    local_date(ended).checked_add(RETENTION_YEARS.years()).unwrap_or(Date::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn berlin_is_cet_in_winter_and_cest_in_summer() -> Result<(), jiff::Error> {
        let offset = |t: &str| -> Result<i32, jiff::Error> { Ok(t.parse::<Timestamp>()?.to_zoned_datetime(berlin()).offset().seconds()) };
        assert_eq!((offset("2026-01-15T12:00:00Z")?, offset("2026-07-15T12:00:00Z")?), (3600, 7200));
        assert_eq!(local_date("2026-03-28T23:30:00Z".parse()?), Date::new(2026, 3, 29)?, "00:30 CET is already the next German day");
        Ok(())
    }

    #[test]
    fn a_measure_is_kept_two_german_years_from_its_end() -> Result<(), jiff::Error> {
        assert_eq!(keep_until("2026-12-31T23:30:00Z".parse()?), Date::new(2029, 1, 1)?, "ended on 1 January in Berlin");
        assert_eq!(keep_until("2028-02-29T12:00:00Z".parse()?), Date::new(2030, 2, 28)?);
        assert_eq!(keep_until("2026-01-15T18:00:00Z".parse()?), Date::new(2028, 1, 15)?);
        Ok(())
    }
}
