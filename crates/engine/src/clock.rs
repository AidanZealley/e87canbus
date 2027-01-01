use std::time::{SystemTime, UNIX_EPOCH};

/// Microseconds since the Unix epoch by this computer's clock, the one clock every time uses.
pub fn now_us() -> u64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    now.unwrap_or_default().as_micros() as u64
}
