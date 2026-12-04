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
}
