//! Conversions that both SQL drivers share: ids, enum texts and timestamps.

use std::str::FromStr;

use time::{OffsetDateTime, UtcOffset};

use crate::{Role, StoreError, UserStatus};

/// The error for a value in the database that does not decode.
pub(crate) fn corrupt(what: &str) -> StoreError {
    StoreError::Db(format!("invalid {what} in the database"))
}

/// Parses an id column.
pub(crate) fn parse_id<T: FromStr>(s: &str, what: &str) -> Result<T, StoreError> {
    s.parse().map_err(|_| corrupt(what))
}

/// The stored text of a role.
pub(crate) fn role_to_text(role: Role) -> &'static str {
    match role {
        Role::Admin => "admin",
        Role::Sender => "sender",
    }
}

/// The role a stored text names.
pub(crate) fn role_from_text(s: &str) -> Result<Role, StoreError> {
    match s {
        "admin" => Ok(Role::Admin),
        "sender" => Ok(Role::Sender),
        _ => Err(corrupt("role")),
    }
}

/// The stored text of a user status.
pub(crate) fn status_to_text(status: UserStatus) -> &'static str {
    match status {
        UserStatus::Active => "active",
        UserStatus::Disabled => "disabled",
    }
}

/// The user status a stored text names.
pub(crate) fn status_from_text(s: &str) -> Result<UserStatus, StoreError> {
    match s {
        "active" => Ok(UserStatus::Active),
        "disabled" => Ok(UserStatus::Disabled),
        _ => Err(corrupt("user status")),
    }
}

/// The instant `t` in UTC with everything below the microsecond dropped.
/// Dropping always moves toward the earlier instant, also before 1970 and
/// before 2000 (where sqlx's own PostgreSQL encoding would move toward the
/// later one). Refuses an instant whose UTC year lies outside `0..=9999`.
pub(crate) fn ts_utc_micros(t: OffsetDateTime) -> Result<OffsetDateTime, StoreError> {
    let out_of_range = || StoreError::Db("timestamp out of range".to_owned());
    let u = t
        .checked_to_offset(UtcOffset::UTC)
        .ok_or_else(out_of_range)?;
    if !(0..=9999).contains(&u.year()) {
        return Err(out_of_range());
    }
    // `nanosecond()` is the non-negative fraction within the second, so
    // cutting it down moves toward the earlier instant.
    let n = u.nanosecond();
    u.replace_nanosecond(n / 1_000 * 1_000)
        .map_err(|_| out_of_range())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ts_utc_micros_truncates_toward_earlier() {
        let before = OffsetDateTime::from_unix_timestamp_nanos(-1).expect("timestamp");
        assert_eq!(
            ts_utc_micros(before)
                .expect("in range")
                .unix_timestamp_nanos(),
            -1_000
        );
        let after = OffsetDateTime::from_unix_timestamp_nanos(1_765_000_000_123_456_789)
            .expect("timestamp");
        assert_eq!(
            ts_utc_micros(after)
                .expect("in range")
                .unix_timestamp_nanos(),
            1_765_000_000_123_456_000
        );
    }

    #[test]
    fn ts_utc_micros_refuses_years_outside_0_to_9999() {
        // Without `time`'s `large-dates` feature year 10000 cannot be built,
        // so the lower bound is tested.
        let date =
            time::Date::from_calendar_date(-1, time::Month::December, 31).expect("valid date");
        let t = date.midnight().assume_utc();
        assert_eq!(
            ts_utc_micros(t),
            Err(StoreError::Db("timestamp out of range".to_owned()))
        );
        let zero = time::Date::from_calendar_date(0, time::Month::January, 1)
            .expect("valid date")
            .midnight()
            .assume_utc();
        assert_eq!(ts_utc_micros(zero), Ok(zero));
    }
}
