//! Schedules (`every 2h`, `daily 03:00`, ...) and when a plan is next due.

use std::fmt;
use std::str::FromStr;

use jiff::Timestamp;
use jiff::civil::{Date, Time, Weekday};
use jiff::tz::TimeZone;
use serde::{Deserialize, Serialize};
use sietch_types::UnixTime;

const MINUTE: u64 = 60;
const HOUR: u64 = 60 * MINUTE;
const DAY: u64 = 24 * HOUR;
const WEEK: u64 = 7 * DAY;

/// The first retry after a failure waits this long; each further failure
/// doubles it, up to [`MAX_BACKOFF`].
const FIRST_BACKOFF: u64 = 15 * MINUTE;
const MAX_BACKOFF: u64 = 4 * HOUR;

/// Cleanup follows a plan's runs at most this often.
const CLEANUP_EVERY: u64 = DAY;
/// How long past due a plan may go without a success before it counts as
/// stale.
const PLAN_STALE_AFTER: u64 = DAY;
/// How long a device may go unheard from before it counts as stale: it
/// says it is running at least every few hours.
const DEVICE_STALE_AFTER: u64 = 2 * DAY;

/// How often a plan runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Schedule {
    /// Only when someone asks.
    Manual,
    /// This many seconds after the last attempt started.
    Every(u64),
    /// At a local time of day, on one weekday or on every day.
    At {
        weekday: Option<Weekday>,
        hour: i8,
        minute: i8,
    },
}

/// Why a schedule couldn't be parsed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error(
    "invalid schedule `{text}`: {reason}; expected `manual`, `hourly`, `daily`, `daily 03:00`, \
     `weekly`, `weekly sun 03:00` or `every 30m` (m, h or d)"
)]
pub struct ScheduleError {
    pub text: String,
    pub reason: &'static str,
}

const WEEKDAYS: [(Weekday, &str, &str); 7] = [
    (Weekday::Monday, "mon", "monday"),
    (Weekday::Tuesday, "tue", "tuesday"),
    (Weekday::Wednesday, "wed", "wednesday"),
    (Weekday::Thursday, "thu", "thursday"),
    (Weekday::Friday, "fri", "friday"),
    (Weekday::Saturday, "sat", "saturday"),
    (Weekday::Sunday, "sun", "sunday"),
];

fn parse_time(text: &str) -> Option<(i8, i8)> {
    let (hour, minute) = text.split_once(':')?;
    if hour.is_empty() || hour.len() > 2 || minute.len() != 2 {
        return None;
    }
    let hour: i8 = hour.parse().ok()?;
    let minute: i8 = minute.parse().ok()?;
    ((0..24).contains(&hour) && (0..60).contains(&minute)).then_some((hour, minute))
}

fn parse_interval(text: &str) -> Result<u64, &'static str> {
    let split = text
        .find(|c: char| !c.is_ascii_digit())
        .ok_or("the interval needs a unit")?;
    let (number, unit) = text.split_at(split);
    let number: u64 = number.parse().map_err(|_| "the interval needs a number")?;
    let unit = match unit {
        "m" => MINUTE,
        "h" => HOUR,
        "d" => DAY,
        _ => return Err("the interval's unit must be m, h or d"),
    };
    let secs = number.checked_mul(unit).ok_or("the interval is too long")?;
    if secs < MINUTE {
        return Err("the interval must be at least a minute");
    }
    // Far beyond any sensible schedule, and keeps time arithmetic in range.
    if secs > 3_650 * DAY {
        return Err("the interval is too long");
    }
    Ok(secs)
}

impl FromStr for Schedule {
    type Err = ScheduleError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let err = |reason| ScheduleError {
            text: text.to_owned(),
            reason,
        };
        let lower = text.to_ascii_lowercase();
        let words: Vec<&str> = lower.split_whitespace().collect();
        let time = |word: &str| parse_time(word).ok_or_else(|| err("the time must be HH:MM"));
        match words.as_slice() {
            ["manual"] => Ok(Self::Manual),
            ["hourly"] => Ok(Self::Every(HOUR)),
            ["daily"] => Ok(Self::Every(DAY)),
            ["weekly"] => Ok(Self::Every(WEEK)),
            ["every", interval] => parse_interval(interval).map(Self::Every).map_err(err),
            ["daily", at] => {
                let (hour, minute) = time(at)?;
                Ok(Self::At {
                    weekday: None,
                    hour,
                    minute,
                })
            }
            ["weekly", day, at] => {
                let weekday = WEEKDAYS
                    .iter()
                    .find(|(_, short, long)| day == short || day == long)
                    .map(|(weekday, ..)| *weekday)
                    .ok_or_else(|| err("the day must be mon, tue, wed, thu, fri, sat or sun"))?;
                let (hour, minute) = time(at)?;
                Ok(Self::At {
                    weekday: Some(weekday),
                    hour,
                    minute,
                })
            }
            ["weekly", _] => Err(err("a weekly schedule on a day needs a time")),
            [] => Err(err("it is empty")),
            _ => Err(err("it isn't a schedule sietch knows")),
        }
    }
}

impl fmt::Display for Schedule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::Manual => f.write_str("manual"),
            Self::Every(HOUR) => f.write_str("hourly"),
            Self::Every(DAY) => f.write_str("daily"),
            Self::Every(WEEK) => f.write_str("weekly"),
            Self::Every(secs) if secs.is_multiple_of(DAY) => write!(f, "every {}d", secs / DAY),
            Self::Every(secs) if secs.is_multiple_of(HOUR) => write!(f, "every {}h", secs / HOUR),
            Self::Every(secs) => write!(f, "every {}m", secs / MINUTE),
            Self::At {
                weekday: None,
                hour,
                minute,
            } => write!(f, "daily {hour:02}:{minute:02}"),
            Self::At {
                weekday: Some(weekday),
                hour,
                minute,
            } => {
                let short = WEEKDAYS
                    .iter()
                    .find(|(w, ..)| *w == weekday)
                    .map_or("?", |(_, short, _)| short);
                write!(f, "weekly {short} {hour:02}:{minute:02}")
            }
        }
    }
}

impl Serialize for Schedule {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Schedule {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        text.parse().map_err(serde::de::Error::custom)
    }
}

/// What a device remembers about a plan's runs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct History {
    /// When the last run started, whatever its outcome.
    pub last_attempt: Option<UnixTime>,
    /// Failed runs since the last success.
    pub failures: u32,
}

/// When a plan runs next.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(tag = "kind", content = "at", rename_all = "snake_case")]
pub enum Next {
    /// The schedule is `manual`.
    Manual,
    /// It has never run, so it runs as soon as it can.
    Now,
    At(UnixTime),
}

impl Next {
    /// Whether the plan should run at `now`.
    pub fn is_due(self, now: UnixTime) -> bool {
        match self {
            Self::Manual => false,
            Self::Now => true,
            Self::At(at) => at <= now,
        }
    }
}

fn timestamp(time: UnixTime) -> Timestamp {
    Timestamp::from_second(time.as_secs()).unwrap_or(if time.as_secs() < 0 {
        Timestamp::MIN
    } else {
        Timestamp::MAX
    })
}

fn add(time: UnixTime, secs: u64) -> UnixTime {
    UnixTime::from_secs(
        time.as_secs()
            .saturating_add(i64::try_from(secs).unwrap_or(i64::MAX)),
    )
}

/// The first `hour:minute` local time strictly after `after`, on `weekday` if
/// given. A time skipped by a clock change runs just after the change; a time
/// that happens twice runs the first time.
fn next_local(
    after: UnixTime,
    tz: &TimeZone,
    weekday: Option<Weekday>,
    hour: i8,
    minute: i8,
) -> UnixTime {
    let start = timestamp(after);
    let time = Time::constant(hour, minute, 0, 0);
    let mut date: Date = start.to_zoned(tz.clone()).date();
    // Eight days covers a weekly time that has just passed today.
    for _ in 0..8 {
        if weekday.is_none_or(|w| date.weekday() == w) {
            let at = date.to_datetime(time).to_zoned(tz.clone());
            if let Ok(at) = at
                && at.timestamp() > start
            {
                return UnixTime::from_secs(at.timestamp().as_second());
            }
        }
        match date.tomorrow() {
            Ok(next) => date = next,
            Err(_) => break,
        }
    }
    add(after, WEEK)
}

/// When a plan with this schedule and history runs next. A run missed while
/// the computer was off or asleep is due once, as soon as it wakes; a failed
/// run is retried with backoff, but never later than the next scheduled run.
pub fn next_run(schedule: Schedule, history: History, tz: &TimeZone) -> Next {
    let Some(last) = history.last_attempt else {
        return match schedule {
            Schedule::Manual => Next::Manual,
            _ => Next::Now,
        };
    };
    let scheduled = match schedule {
        Schedule::Manual => return Next::Manual,
        Schedule::Every(secs) => add(last, secs),
        Schedule::At {
            weekday,
            hour,
            minute,
        } => next_local(last, tz, weekday, hour, minute),
    };
    if history.failures == 0 {
        return Next::At(scheduled);
    }
    let doublings = (history.failures - 1).min(16);
    let backoff = FIRST_BACKOFF
        .saturating_mul(1 << doublings)
        .min(MAX_BACKOFF);
    Next::At(scheduled.min(add(last, backoff)))
}

/// Whether a successful run should be followed by a cleanup, given when the
/// plan was last cleaned up.
pub fn cleanup_due(last_cleanup: Option<UnixTime>, now: UnixTime) -> bool {
    last_cleanup.is_none_or(|last| add(last, CLEANUP_EVERY) <= now)
}

/// Whether a plan has gone a day past due without a success. A plan that
/// never succeeded shows as failing, not stale; a manual one is never due.
pub fn plan_is_stale(
    schedule: Schedule,
    last_success: Option<UnixTime>,
    tz: &TimeZone,
    now: UnixTime,
) -> bool {
    let Some(last_success) = last_success else {
        return false;
    };
    let history = History {
        last_attempt: Some(last_success),
        failures: 0,
    };
    match next_run(schedule, history, tz) {
        Next::At(due) => add(due, PLAN_STALE_AFTER) <= now,
        Next::Manual | Next::Now => false,
    }
}

/// Whether a device last heard from at `seen_at` counts as stale.
pub fn device_is_stale(seen_at: UnixTime, now: UnixTime) -> bool {
    add(seen_at, DEVICE_STALE_AFTER) <= now
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tz() -> TimeZone {
        // Central European time: clocks go forward at 02:00 on the last
        // Sunday of March and back at 03:00 on the last Sunday of October.
        TimeZone::posix("CET-1CEST,M3.5.0,M10.5.0/3").unwrap()
    }

    fn local(text: &str) -> UnixTime {
        let dt: jiff::civil::DateTime = text.parse().unwrap();
        UnixTime::from_secs(dt.to_zoned(tz()).unwrap().timestamp().as_second())
    }

    fn show(time: UnixTime) -> String {
        timestamp(time)
            .to_zoned(tz())
            .strftime("%Y-%m-%d %H:%M %Z")
            .to_string()
    }

    fn after(schedule: &str, last: &str) -> String {
        let history = History {
            last_attempt: Some(local(last)),
            failures: 0,
        };
        match next_run(schedule.parse().unwrap(), history, &tz()) {
            Next::At(at) => show(at),
            other => format!("{other:?}"),
        }
    }

    #[test]
    fn schedules_parse_and_print() {
        for (text, shown) in [
            ("manual", "manual"),
            ("hourly", "hourly"),
            ("every 60m", "hourly"),
            ("Daily", "daily"),
            ("every 1d", "daily"),
            ("weekly", "weekly"),
            ("every 30m", "every 30m"),
            ("every 90m", "every 90m"),
            ("every 2h", "every 2h"),
            ("every 3d", "every 3d"),
            ("daily 03:00", "daily 03:00"),
            ("daily 7:05", "daily 07:05"),
            ("weekly sun 03:00", "weekly sun 03:00"),
            ("weekly Sunday 23:59", "weekly sun 23:59"),
        ] {
            let schedule: Schedule = text.parse().unwrap();
            assert_eq!(schedule.to_string(), shown, "{text}");
            assert_eq!(shown.parse::<Schedule>().unwrap(), schedule, "{shown}");
        }
    }

    #[test]
    fn bad_schedules_say_why() {
        for (text, reason) in [
            ("", "it is empty"),
            ("sometimes", "it isn't a schedule sietch knows"),
            ("every 30", "the interval needs a unit"),
            ("every 30s", "the interval's unit must be m, h or d"),
            ("every 0m", "the interval must be at least a minute"),
            ("every 99999d", "the interval is too long"),
            ("every m", "the interval needs a number"),
            ("daily 24:00", "the time must be HH:MM"),
            ("daily 3", "the time must be HH:MM"),
            ("daily 03:5", "the time must be HH:MM"),
            ("weekly sun", "a weekly schedule on a day needs a time"),
            (
                "weekly someday 03:00",
                "the day must be mon, tue, wed, thu, fri, sat or sun",
            ),
        ] {
            let err = text.parse::<Schedule>().unwrap_err();
            assert_eq!(err.reason, reason, "{text}");
        }
        assert!(
            "x".parse::<Schedule>()
                .unwrap_err()
                .to_string()
                .starts_with("invalid schedule `x`: ")
        );
    }

    #[test]
    fn schedules_deserialize_from_toml() {
        #[derive(Debug, Deserialize)]
        struct Plan {
            schedule: Schedule,
        }
        let plan: Plan = toml::from_str("schedule = \"daily 03:00\"").unwrap();
        assert_eq!(plan.schedule.to_string(), "daily 03:00");
        let err = toml::from_str::<Plan>("schedule = \"often\"").unwrap_err();
        assert!(err.message().contains("invalid schedule `often`"), "{err}");
    }

    #[test]
    fn a_plan_that_never_ran_runs_now_unless_manual() {
        let never = History::default();
        assert_eq!(next_run(Schedule::Every(HOUR), never, &tz()), Next::Now);
        assert_eq!(
            next_run("daily 03:00".parse().unwrap(), never, &tz()),
            Next::Now
        );
        assert_eq!(next_run(Schedule::Manual, never, &tz()), Next::Manual);
        let ran = History {
            last_attempt: Some(local("2026-01-01T00:00")),
            failures: 3,
        };
        assert_eq!(next_run(Schedule::Manual, ran, &tz()), Next::Manual);
        assert!(!Next::Manual.is_due(UnixTime::from_secs(i64::MAX)));
        assert!(Next::Now.is_due(UnixTime::from_secs(0)));
    }

    #[test]
    fn intervals_count_from_the_last_attempt() {
        assert_eq!(after("hourly", "2026-06-01T10:17"), "2026-06-01 11:17 CEST");
        assert_eq!(
            after("every 30m", "2026-06-01T23:45"),
            "2026-06-02 00:15 CEST"
        );
        assert_eq!(
            after("every 3d", "2026-06-01T10:00"),
            "2026-06-04 10:00 CEST"
        );
    }

    #[test]
    fn times_of_day_are_local_and_strictly_after() {
        assert_eq!(
            after("daily 03:00", "2026-06-01T02:59"),
            "2026-06-01 03:00 CEST"
        );
        assert_eq!(
            after("daily 03:00", "2026-06-01T03:00"),
            "2026-06-02 03:00 CEST"
        );
        assert_eq!(
            after("daily 03:00", "2026-06-01T10:00"),
            "2026-06-02 03:00 CEST"
        );
        // 2026-06-01 is a Monday.
        assert_eq!(
            after("weekly mon 03:00", "2026-06-01T02:00"),
            "2026-06-01 03:00 CEST"
        );
        assert_eq!(
            after("weekly mon 03:00", "2026-06-01T04:00"),
            "2026-06-08 03:00 CEST"
        );
        assert_eq!(
            after("weekly sun 23:30", "2026-06-01T04:00"),
            "2026-06-07 23:30 CEST"
        );
    }

    #[test]
    fn clock_changes_neither_skip_nor_repeat_a_run() {
        // 02:30 doesn't exist on 2026-03-29: the run happens just after the
        // clocks go forward.
        assert_eq!(
            after("daily 02:30", "2026-03-28T12:00"),
            "2026-03-29 03:30 CEST"
        );
        // 02:30 happens twice on 2026-10-25: the run happens the first time,
        // and the next one is the day after.
        assert_eq!(
            after("daily 02:30", "2026-10-24T12:00"),
            "2026-10-25 02:30 CEST"
        );
        let first = local("2026-10-25T02:30");
        let history = History {
            last_attempt: Some(first),
            failures: 0,
        };
        let Next::At(next) = next_run("daily 02:30".parse().unwrap(), history, &tz()) else {
            panic!("expected a time");
        };
        assert_eq!(show(next), "2026-10-26 02:30 CET");
        // A day across the change is still the same local time.
        assert_eq!(
            after("daily 03:00", "2026-03-28T12:00"),
            "2026-03-29 03:00 CEST"
        );
    }

    #[test]
    fn missed_runs_catch_up_once() {
        // Asleep from Friday evening to Monday morning: an hourly and a
        // daily plan are each due once, at wake, and then again on schedule.
        let wake = local("2026-06-08T08:00");
        for schedule in ["hourly", "daily 03:00", "weekly sat 12:00"] {
            let schedule: Schedule = schedule.parse().unwrap();
            let slept = History {
                last_attempt: Some(local("2026-06-05T20:00")),
                failures: 0,
            };
            let next = next_run(schedule, slept, &tz());
            assert!(next.is_due(wake), "{schedule}");
            let ran = History {
                last_attempt: Some(wake),
                failures: 0,
            };
            assert!(!next_run(schedule, ran, &tz()).is_due(wake), "{schedule}");
        }
    }

    #[test]
    fn failures_back_off_up_to_the_next_scheduled_run() {
        let last = local("2026-06-01T10:00");
        let retry = |schedule: &str, failures| {
            let history = History {
                last_attempt: Some(last),
                failures,
            };
            match next_run(schedule.parse().unwrap(), history, &tz()) {
                Next::At(at) => (at.as_secs() - last.as_secs()) / 60,
                other => panic!("{other:?}"),
            }
        };
        assert_eq!(retry("daily", 1), 15);
        assert_eq!(retry("daily", 2), 30);
        assert_eq!(retry("daily", 3), 60);
        assert_eq!(retry("daily", 5), 240);
        assert_eq!(retry("daily", 60), 240);
        assert_eq!(retry("every 20m", 2), 20);
        assert_eq!(retry("daily 10:10", 1), 10);
    }

    #[test]
    fn cleanup_follows_at_most_daily() {
        let now = UnixTime::from_secs(1_000_000);
        assert!(cleanup_due(None, now));
        assert!(!cleanup_due(
            Some(UnixTime::from_secs(1_000_000 - 3_600)),
            now
        ));
        assert!(cleanup_due(
            Some(UnixTime::from_secs(1_000_000 - 86_400)),
            now
        ));
    }

    #[test]
    fn a_plan_is_stale_a_day_past_due() {
        let success = UnixTime::from_secs(1_000_000);
        let stale = |schedule: &str, hours: i64| {
            plan_is_stale(
                schedule.parse().unwrap(),
                Some(success),
                &tz(),
                UnixTime::from_secs(1_000_000 + hours * 3600),
            )
        };
        assert!(!stale("every 1h", 24));
        assert!(stale("every 1h", 25));
        assert!(!stale("every 1d", 47));
        assert!(stale("every 1d", 48));
        assert!(!stale("manual", 10_000));
        assert!(!plan_is_stale(
            "every 1h".parse().unwrap(),
            None,
            &tz(),
            UnixTime::from_secs(i64::MAX / 2)
        ));
    }

    #[test]
    fn a_device_is_stale_after_two_days() {
        let seen = UnixTime::from_secs(1_000_000);
        assert!(!device_is_stale(
            seen,
            UnixTime::from_secs(1_000_000 + 47 * 3600)
        ));
        assert!(device_is_stale(
            seen,
            UnixTime::from_secs(1_000_000 + 48 * 3600)
        ));
    }
}
