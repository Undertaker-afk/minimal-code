//! Retry policies for failed jobs.
//!
//! Policies decide whether a failed attempt should be retried and, if so, when.
//! Jitter is deterministic: derived from the job id so tests and replay are
//! stable.

use depot_core::{DomainError, DomainResult, Id, Timestamp};

use crate::job::JobTag;

/// Decision returned by a retry policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetryDecision {
    /// Retry at the given timestamp.
    RetryAt(Timestamp),
    /// No more retries; the job should be dead-lettered.
    Exhausted,
}

/// Retry policy configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RetryPolicy {
    /// Never retry.
    None,
    /// Fixed delay between attempts.
    Fixed {
        /// Delay in milliseconds between attempts.
        delay_ms: i64,
        /// Maximum number of retries (not counting the initial attempt).
        max_retries: u32,
    },
    /// Exponential backoff with cap and deterministic jitter.
    Exponential {
        /// Base delay in milliseconds for retry 1.
        base_ms: i64,
        /// Maximum delay cap in milliseconds.
        cap_ms: i64,
        /// Maximum jitter window in milliseconds; actual jitter is in
        /// `[0, jitter_window_ms)`.
        jitter_ms: i64,
        /// Maximum number of retries (not counting the initial attempt).
        max_retries: u32,
    },
}

impl RetryPolicy {
    /// Validates policy parameters.
    pub fn validate(&self) -> DomainResult<()> {
        match self {
            RetryPolicy::None => Ok(()),
            RetryPolicy::Fixed {
                delay_ms,
                max_retries: _,
            } => {
                if *delay_ms < 0 {
                    return Err(DomainError::invalid("delay_ms", "must be >= 0"));
                }
                Ok(())
            }
            RetryPolicy::Exponential {
                base_ms,
                cap_ms,
                jitter_ms,
                max_retries: _,
            } => {
                if *base_ms < 0 {
                    return Err(DomainError::invalid("base_ms", "must be >= 0"));
                }
                if *cap_ms < 0 {
                    return Err(DomainError::invalid("cap_ms", "must be >= 0"));
                }
                if *jitter_ms < 0 {
                    return Err(DomainError::invalid("jitter_ms", "must be >= 0"));
                }
                if *cap_ms < *base_ms {
                    return Err(DomainError::invalid(
                        "cap_ms",
                        "must be >= base_ms",
                    ));
                }
                Ok(())
            }
        }
    }

    /// Returns the configured maximum retries, or 0 for `None`.
    pub fn max_retries(&self) -> u32 {
        match self {
            RetryPolicy::None => 0,
            RetryPolicy::Fixed { max_retries, .. } => *max_retries,
            RetryPolicy::Exponential { max_retries, .. } => *max_retries,
        }
    }

    /// Evaluates the policy for a failed attempt.
    ///
    /// `attempt` is the 1-based attempt number that just failed.
    /// `now` is the timestamp when the failure was observed.
    /// `job_id` seeds deterministic jitter for exponential backoff.
    pub fn decide(
        &self,
        attempt: u32,
        now: Timestamp,
        job_id: &Id<JobTag>,
    ) -> RetryDecision {
        let retries_used = attempt.saturating_sub(1);
        match self {
            RetryPolicy::None => RetryDecision::Exhausted,
            RetryPolicy::Fixed {
                delay_ms,
                max_retries,
            } => {
                if retries_used >= *max_retries {
                    RetryDecision::Exhausted
                } else {
                    RetryDecision::RetryAt(now.plus_millis(*delay_ms))
                }
            }
            RetryPolicy::Exponential {
                base_ms,
                cap_ms,
                jitter_ms,
                max_retries,
            } => {
                if retries_used >= *max_retries {
                    return RetryDecision::Exhausted;
                }
                let exp = retries_used.min(30);
                let factor = 1i64 << exp;
                let raw = base_ms.saturating_mul(factor);
                let capped = raw.min(*cap_ms);
                let jitter = deterministic_jitter(job_id, attempt, *jitter_ms);
                let delay = capped.saturating_add(jitter).min(i64::MAX / 2);
                RetryDecision::RetryAt(now.plus_millis(delay))
            }
        }
    }
}

/// Deterministic jitter in `[0, window_ms)`.
///
/// The value is derived from the job id string and attempt number using a stable
/// FNV-1a hash. This keeps retry schedules reproducible in tests.
pub fn deterministic_jitter(job_id: &Id<JobTag>, attempt: u32, window_ms: i64) -> i64 {
    if window_ms <= 0 {
        return 0;
    }
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in job_id.as_str().as_bytes() {
        hash ^= *b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    for b in attempt.to_le_bytes() {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    (hash % window_ms as u64) as i64
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::job::JobId;

    fn ts(ms: i64) -> Timestamp {
        Timestamp::from_millis(ms)
    }

    #[test]
    fn fixed_retry_and_exhaustion() {
        let policy = RetryPolicy::Fixed {
            delay_ms: 1000,
            max_retries: 2,
        };
        let id = JobId::new("job-1");
        assert_eq!(
            policy.decide(1, ts(10_000), &id),
            RetryDecision::RetryAt(ts(11_000))
        );
        assert_eq!(
            policy.decide(2, ts(11_000), &id),
            RetryDecision::RetryAt(ts(12_000))
        );
        assert_eq!(policy.decide(3, ts(12_000), &id), RetryDecision::Exhausted);
    }

    #[test]
    fn exponential_is_deterministic_and_capped() {
        let policy = RetryPolicy::Exponential {
            base_ms: 100,
            cap_ms: 500,
            jitter_ms: 50,
            max_retries: 10,
        };
        let id = JobId::new("job-abc");
        let d1 = policy.decide(1, ts(0), &id);
        let d1b = policy.decide(1, ts(0), &id);
        assert_eq!(d1, d1b);
        let RetryDecision::RetryAt(t1) = d1 else {
            panic!("expected retry");
        };
        assert!(t1.millis() >= 100 && t1.millis() < 150);

        let RetryDecision::RetryAt(t5) = policy.decide(5, ts(0), &id) else {
            panic!("expected retry");
        };
        assert!(t5.millis() >= 500 && t5.millis() < 550);
    }

    #[test]
    fn jitter_zero_window() {
        let id = JobId::new("job");
        assert_eq!(deterministic_jitter(&id, 1, 0), 0);
        assert_eq!(deterministic_jitter(&id, 1, -1), 0);
    }

    #[test]
    fn policy_validation() {
        let bad = RetryPolicy::Exponential {
            base_ms: 100,
            cap_ms: 50,
            jitter_ms: 0,
            max_retries: 1,
        };
        assert!(bad.validate().is_err());
    }
}
