use governor::{DefaultDirectRateLimiter, Quota, RateLimiter};
use std::{
    collections::HashMap,
    net::IpAddr,
    num::NonZeroU32,
    sync::Mutex,
    time::{Duration, Instant},
};

/// Per-IP GCRA limiter. Successful logins can clear their own bucket.
pub struct LoginRateLimiter {
    buckets: Mutex<HashMap<IpAddr, (DefaultDirectRateLimiter, Instant)>>,
    quota: Quota,
    window: Duration,
}

impl LoginRateLimiter {
    pub fn new(max_attempts: usize, window_secs: u64) -> Self {
        let burst = NonZeroU32::new(max_attempts.max(1).min(u32::MAX as usize) as u32).unwrap();
        let window = Duration::from_secs(window_secs.max(1));
        let quota = Quota::with_period(window / burst.get())
            .unwrap()
            .allow_burst(burst);
        Self {
            buckets: Mutex::new(HashMap::new()),
            quota,
            window,
        }
    }
    pub fn check_and_record(&self, ip: IpAddr) -> bool {
        let mut buckets = self.buckets.lock().expect("limiter poisoned");
        let now = Instant::now();
        if buckets.len() > 1000 {
            buckets.retain(|_, (_, seen)| now.duration_since(*seen) < self.window);
        }
        let (limiter, seen) = buckets
            .entry(ip)
            .or_insert_with(|| (RateLimiter::direct(self.quota), now));
        *seen = now;
        limiter.check().is_ok()
    }
    pub fn clear(&self, ip: IpAddr) {
        self.buckets.lock().expect("limiter poisoned").remove(&ip);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{IpAddr, Ipv4Addr};
    use std::thread;

    #[test]
    fn test_allows_within_limit() {
        let limiter = LoginRateLimiter::new(3, 60);
        let ip = IpAddr::V4(Ipv4Addr::new(192, 168, 1, 1));

        assert!(limiter.check_and_record(ip));
        assert!(limiter.check_and_record(ip));
        assert!(limiter.check_and_record(ip));
    }

    #[test]
    fn test_blocks_over_limit() {
        let limiter = LoginRateLimiter::new(3, 60);
        let ip = IpAddr::V4(Ipv4Addr::new(192, 168, 1, 2));

        assert!(limiter.check_and_record(ip));
        assert!(limiter.check_and_record(ip));
        assert!(limiter.check_and_record(ip));
        assert!(!limiter.check_and_record(ip)); // blocked
    }

    #[test]
    fn test_different_ips_independent() {
        let limiter = LoginRateLimiter::new(2, 60);
        let ip_a = IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1));
        let ip_b = IpAddr::V4(Ipv4Addr::new(10, 0, 0, 2));

        assert!(limiter.check_and_record(ip_a));
        assert!(limiter.check_and_record(ip_a));
        assert!(!limiter.check_and_record(ip_a)); // blocked

        assert!(limiter.check_and_record(ip_b)); // still allowed
        assert!(limiter.check_and_record(ip_b));
        assert!(!limiter.check_and_record(ip_b));
    }

    #[test]
    fn test_clear_resets_counter() {
        let limiter = LoginRateLimiter::new(2, 60);
        let ip = IpAddr::V4(Ipv4Addr::new(10, 0, 0, 3));

        assert!(limiter.check_and_record(ip));
        assert!(limiter.check_and_record(ip));
        assert!(!limiter.check_and_record(ip));

        limiter.clear(ip);
        assert!(limiter.check_and_record(ip));
    }

    #[test]
    fn test_window_expires() {
        let limiter = LoginRateLimiter::new(2, 1); // 1-second window
        let ip = IpAddr::V4(Ipv4Addr::new(10, 0, 0, 4));

        assert!(limiter.check_and_record(ip));
        assert!(limiter.check_and_record(ip));
        assert!(!limiter.check_and_record(ip));

        // Wait for window to expire
        thread::sleep(Duration::from_millis(1100));

        assert!(limiter.check_and_record(ip));
    }
}
