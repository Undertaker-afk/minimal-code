use depot_core::{DomainError, DomainResult, Timestamp};
use std::collections::HashMap;

/// Key identifying a rate-limit bucket/window.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RateLimitKey(pub String);

impl RateLimitKey {
    pub fn new(s: impl Into<String>) -> DomainResult<Self> {
        let s = s.into();
        let trimmed = s.trim();
        if trimmed.is_empty() {
            return Err(DomainError::invalid("rate_limit_key", "must not be empty"));
        }
        if trimmed.len() > 256 {
            return Err(DomainError::invalid("rate_limit_key", "too long"));
        }
        Ok(RateLimitKey(trimmed.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<&str> for RateLimitKey {
    fn from(s: &str) -> Self {
        RateLimitKey(s.to_string())
    }
}

/// Result of a rate-limit check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RateLimitDecision {
    pub allowed: bool,
    pub remaining: u64,
    pub retry_after_ms: i64,
    pub limit: u64,
}

impl RateLimitDecision {
    pub fn allow(remaining: u64, limit: u64) -> Self {
        RateLimitDecision { allowed: true, remaining, retry_after_ms: 0, limit }
    }
    pub fn deny(retry_after_ms: i64, limit: u64) -> Self {
        RateLimitDecision { allowed: false, remaining: 0, retry_after_ms: retry_after_ms.max(0), limit }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct TokenBucketState {
    tokens_milli: i64,
    last_refill_ms: i64,
}

/// Token bucket rate limiter.
#[derive(Debug, Clone)]
pub struct TokenBucketLimiter {
    capacity: u64,
    refill_per_second: u64,
    cost_per_request: u64,
    buckets: HashMap<String, TokenBucketState>,
}

impl TokenBucketLimiter {
    pub fn new(capacity: u64, refill_per_second: u64) -> DomainResult<Self> {
        Self::with_cost(capacity, refill_per_second, 1)
    }

    pub fn with_cost(capacity: u64, refill_per_second: u64, cost_per_request: u64) -> DomainResult<Self> {
        if capacity == 0 {
            return Err(DomainError::invalid("capacity", "must be > 0"));
        }
        if refill_per_second == 0 {
            return Err(DomainError::invalid("refill_per_second", "must be > 0"));
        }
        if cost_per_request == 0 {
            return Err(DomainError::invalid("cost_per_request", "must be > 0"));
        }
        Ok(TokenBucketLimiter {
            capacity,
            refill_per_second,
            cost_per_request,
            buckets: HashMap::new(),
        })
    }

    pub fn capacity(&self) -> u64 { self.capacity }
    pub fn refill_per_second(&self) -> u64 { self.refill_per_second }

    pub fn check(&mut self, key: &RateLimitKey, now: Timestamp) -> RateLimitDecision {
        self.check_n(key, now, self.cost_per_request)
    }

    pub fn check_n(&mut self, key: &RateLimitKey, now: Timestamp, cost: u64) -> RateLimitDecision {
        let cap_milli = (self.capacity as i64).saturating_mul(1000);
        let cost_milli = (cost as i64).saturating_mul(1000);
        let refill_milli_per_ms = self.refill_per_second as i64;

        let state = self.buckets.entry(key.as_str().to_string()).or_insert(TokenBucketState {
            tokens_milli: cap_milli,
            last_refill_ms: now.millis(),
        });

        let elapsed_ms = (now.millis() - state.last_refill_ms).max(0);
        if elapsed_ms > 0 {
            let refill = elapsed_ms.saturating_mul(refill_milli_per_ms);
            state.tokens_milli = (state.tokens_milli.saturating_add(refill)).min(cap_milli);
            state.last_refill_ms = now.millis();
        }

        if state.tokens_milli >= cost_milli {
            state.tokens_milli -= cost_milli;
            let remaining = (state.tokens_milli / 1000).max(0) as u64;
            RateLimitDecision::allow(remaining, self.capacity)
        } else {
            let deficit = cost_milli - state.tokens_milli;
            let retry_after_ms = if refill_milli_per_ms > 0 {
                (deficit + refill_milli_per_ms - 1) / refill_milli_per_ms
            } else {
                i64::MAX / 2
            };
            RateLimitDecision::deny(retry_after_ms, self.capacity)
        }
    }

    pub fn remaining(&mut self, key: &RateLimitKey, now: Timestamp) -> u64 {
        let cap_milli = (self.capacity as i64).saturating_mul(1000);
        let refill_milli_per_ms = self.refill_per_second as i64;
        let state = self.buckets.entry(key.as_str().to_string()).or_insert(TokenBucketState {
            tokens_milli: cap_milli,
            last_refill_ms: now.millis(),
        });
        let elapsed_ms = (now.millis() - state.last_refill_ms).max(0);
        let tokens = if elapsed_ms > 0 {
            (state.tokens_milli.saturating_add(elapsed_ms.saturating_mul(refill_milli_per_ms))).min(cap_milli)
        } else {
            state.tokens_milli
        };
        (tokens / 1000).max(0) as u64
    }

    pub fn reset(&mut self, key: &RateLimitKey) {
        self.buckets.remove(key.as_str());
    }

    pub fn key_count(&self) -> usize {
        self.buckets.len()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FixedWindowState {
    window_start_ms: i64,
    count: u64,
}

/// Fixed window rate limiter.
#[derive(Debug, Clone)]
pub struct FixedWindowLimiter {
    limit: u64,
    window_ms: i64,
    windows: HashMap<String, FixedWindowState>,
}

impl FixedWindowLimiter {
    pub fn new(limit: u64, window_ms: i64) -> DomainResult<Self> {
        if limit == 0 {
            return Err(DomainError::invalid("limit", "must be > 0"));
        }
        if window_ms <= 0 {
            return Err(DomainError::invalid("window_ms", "must be > 0"));
        }
        Ok(FixedWindowLimiter { limit, window_ms, windows: HashMap::new() })
    }

    pub fn limit(&self) -> u64 { self.limit }
    pub fn window_ms(&self) -> i64 { self.window_ms }

    pub fn check(&mut self, key: &RateLimitKey, now: Timestamp) -> RateLimitDecision {
        let now_ms = now.millis();
        let state = self.windows.entry(key.as_str().to_string()).or_insert(FixedWindowState {
            window_start_ms: now_ms,
            count: 0,
        });

        if now_ms - state.window_start_ms >= self.window_ms {
            state.window_start_ms = now_ms;
            state.count = 0;
        }

        if state.count < self.limit {
            state.count += 1;
            let remaining = self.limit - state.count;
            RateLimitDecision::allow(remaining, self.limit)
        } else {
            let retry_after_ms = (state.window_start_ms + self.window_ms) - now_ms;
            RateLimitDecision::deny(retry_after_ms.max(0), self.limit)
        }
    }

    pub fn remaining(&self, key: &RateLimitKey, now: Timestamp) -> u64 {
        match self.windows.get(key.as_str()) {
            None => self.limit,
            Some(state) => {
                if now.millis() - state.window_start_ms >= self.window_ms {
                    self.limit
                } else {
                    self.limit.saturating_sub(state.count)
                }
            }
        }
    }

    pub fn reset(&mut self, key: &RateLimitKey) {
        self.windows.remove(key.as_str());
    }

    pub fn key_count(&self) -> usize {
        self.windows.len()
    }

    pub fn purge_expired(&mut self, now: Timestamp) -> usize {
        let before = self.windows.len();
        let now_ms = now.millis();
        self.windows.retain(|_, s| now_ms - s.window_start_ms < self.window_ms);
        before - self.windows.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use depot_core::Timestamp;

    fn ts(ms: i64) -> Timestamp { Timestamp::from_millis(ms) }
    fn key(s: &str) -> RateLimitKey { RateLimitKey::new(s).unwrap() }

    #[test]
    fn token_bucket_allows_then_denies() {
        let mut lim = TokenBucketLimiter::new(2, 1).unwrap();
        let k = key("u1");
        assert!(lim.check(&k, ts(0)).allowed);
        assert!(lim.check(&k, ts(0)).allowed);
        let d = lim.check(&k, ts(0));
        assert!(!d.allowed);
        assert!(d.retry_after_ms > 0);
        assert!(lim.check(&k, ts(1000)).allowed);
    }

    #[test]
    fn fixed_window_resets() {
        let mut lim = FixedWindowLimiter::new(2, 1000).unwrap();
        let k = key("ip");
        assert!(lim.check(&k, ts(0)).allowed);
        assert!(lim.check(&k, ts(10)).allowed);
        assert!(!lim.check(&k, ts(20)).allowed);
        assert!(lim.check(&k, ts(1000)).allowed);
    }
}
