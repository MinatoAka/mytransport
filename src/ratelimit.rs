use std::sync::Mutex;
use std::time::{Duration, Instant};

pub struct RateLimiter {
    interval: Duration,
    last: Mutex<Option<Instant>>,
}

impl RateLimiter {
    pub fn new(req_per_sec: u32) -> Self {
        let rps = if req_per_sec == 0 { 1 } else { req_per_sec };
        Self {
            interval: Duration::from_secs(1) / rps,
            last: Mutex::new(None),
        }
    }

    pub fn wait_with_deadline(&self, deadline: Instant) -> bool {
        if self.interval.is_zero() {
            return true;
        }
        let mut last = self.last.lock().unwrap();
        let now = Instant::now();
        if now >= deadline {
            return false;
        }
        if let Some(prev) = *last {
            let elapsed = now.duration_since(prev);
            if elapsed < self.interval {
                let need = self.interval - elapsed;
                let remaining = deadline - now;
                if need > remaining {
                    std::thread::sleep(remaining);
                    return false;
                }
                std::thread::sleep(need);
            }
        }
        *last = Some(Instant::now());
        true
    }
}
