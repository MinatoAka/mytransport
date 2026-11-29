use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const MAX_RETRY_WAIT: Duration = Duration::from_secs(60);

pub fn should_retry(code: u16) -> bool {
    code >= 500 || code == 429
}

pub fn parse_retry_after(v: &str) -> Duration {
    let v = v.trim();
    if v.is_empty() {
        return Duration::ZERO;
    }
    if let Ok(secs) = v.parse::<i64>() {
        if secs <= 0 {
            return Duration::ZERO;
        }
        return Duration::from_secs(secs as u64);
    }
    if let Ok(when) = httpdate::parse_http_date(v) {
        if let Ok(d) = when.duration_since(SystemTime::now()) {
            return d;
        }
    }
    Duration::ZERO
}

// Sama kayak Go: rand.Intn(2000), 0-2000ms.
// Tanpa dependency rand, pakai nanos dari clock.
// Random-nya sengaja di sini, bukan di lib inti.
pub fn jitter_0_2000_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos() as u64 % 2000)
        .unwrap_or(0)
}

pub fn sleep_with_deadline(d: Duration, deadline: Instant) -> bool {
    let now = Instant::now();
    if now >= deadline {
        return false;
    }
    let remaining = deadline - now;
    let to_sleep = d.min(remaining);
    std::thread::sleep(to_sleep);
    Instant::now() < deadline || to_sleep < d
}
