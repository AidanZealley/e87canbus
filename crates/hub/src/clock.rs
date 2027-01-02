use std::sync::LazyLock;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use cancraft_core::can::{Frame, TimedFrame};

/// How long a frame can have waited in the kernel. Longer means the Pi's clock was just set.
#[cfg(target_os = "linux")]
const LONGEST_WAIT: Duration = Duration::from_secs(10);

static STARTED: LazyLock<(Instant, Duration)> = LazyLock::new(|| {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    (Instant::now(), now.unwrap_or_default())
});

/// The hub's clock, in microseconds since 1970. It counts steadily from when the hub started, so
/// times do not jump when the Pi finds the right time on a network. Laptops correct for the rest.
pub fn now_us() -> u64 {
    let (started, at) = *STARTED;
    (at + started.elapsed()).as_micros() as u64
}

/// When something the kernel stamped with the Pi's own clock happened, by the hub's clock.
#[cfg(target_os = "linux")]
pub fn at_us(stamp: SystemTime) -> u64 {
    let waited = stamp.elapsed().unwrap_or_default().min(LONGEST_WAIT);
    now_us().saturating_sub(waited.as_micros() as u64)
}

/// A frame that is happening now.
pub fn timed(frame: Frame, sent: bool) -> TimedFrame {
    TimedFrame {
        at_us: now_us(),
        frame,
        sent,
    }
}
