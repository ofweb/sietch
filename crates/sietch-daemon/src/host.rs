//! What the core needs from the world: the time and the device's state.
//! Tests inject both.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use jiff::tz::TimeZone;
use sietch_sched::Conditions;
use sietch_types::UnixTime;

pub trait Host: Send + 'static {
    fn now(&self) -> UnixTime;
    fn time_zone(&self) -> TimeZone;
    fn conditions(&self) -> Conditions;
    /// How long the core sleeps between looks at the schedules.
    fn tick(&self) -> Duration;
}

fn system_now() -> UnixTime {
    UnixTime::from_secs(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64),
    )
}

/// The real clock, and conditions read every half minute in the background.
pub struct SystemHost {
    conditions: Arc<Mutex<Conditions>>,
    tick: Duration,
}

impl SystemHost {
    /// Starts reading the device's conditions; needs a tokio runtime.
    pub fn start(tick: Duration) -> Self {
        let conditions = Arc::new(Mutex::new(Conditions::default()));
        let shared = Arc::clone(&conditions);
        tokio::spawn(async move {
            loop {
                let now = sietch_os::conditions().await;
                if let Ok(mut current) = shared.lock() {
                    *current = now;
                }
                tokio::time::sleep(Duration::from_secs(30)).await;
            }
        });
        Self { conditions, tick }
    }
}

impl Host for SystemHost {
    fn now(&self) -> UnixTime {
        system_now()
    }

    fn time_zone(&self) -> TimeZone {
        TimeZone::system()
    }

    fn conditions(&self) -> Conditions {
        self.conditions.lock().map(|c| *c).unwrap_or_default()
    }

    // The core also re-reads the wall clock after every message, but a
    // sleeping computer's monotonic timers stop: waking at least every
    // `tick` notices a jump in the wall clock soon after resuming.
    fn tick(&self) -> Duration {
        self.tick
    }
}

/// For end-to-end tests only: the time is read from a file holding Unix
/// seconds (`SIETCH_TEST_CLOCK`), and the conditions from a JSON file
/// (`SIETCH_TEST_CONDITIONS`), so a test can move time and unplug power.
pub struct TestHost {
    pub clock: PathBuf,
    pub conditions: Option<PathBuf>,
}

impl TestHost {
    pub fn from_env() -> Option<Self> {
        let clock = std::env::var_os("SIETCH_TEST_CLOCK")?;
        Some(Self {
            clock: clock.into(),
            conditions: std::env::var_os("SIETCH_TEST_CONDITIONS").map(Into::into),
        })
    }
}

impl Host for TestHost {
    fn now(&self) -> UnixTime {
        std::fs::read_to_string(&self.clock)
            .ok()
            .and_then(|text| text.trim().parse().ok())
            .map_or_else(system_now, UnixTime::from_secs)
    }

    fn time_zone(&self) -> TimeZone {
        TimeZone::system()
    }

    fn conditions(&self) -> Conditions {
        self.conditions
            .as_ref()
            .and_then(|path| std::fs::read_to_string(path).ok())
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    fn tick(&self) -> Duration {
        Duration::from_millis(100)
    }
}
