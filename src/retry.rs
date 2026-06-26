use std::future::Future;
use std::pin::Pin;
use std::time::{Duration, SystemTime};

use crate::error::{map_status, Error};

/// Injectable sleep, so retry/backoff timing is deterministic in tests.
///
/// Production uses [`TokioSleeper`] (real `tokio::time::sleep`); tests inject a
/// recorder to assert attempt count and honored delays without waiting.
pub trait Sleeper: Send + Sync {
    /// Sleep for `dur`.
    fn sleep(&self, dur: Duration) -> Pin<Box<dyn Future<Output = ()> + Send + '_>>;
}

/// [`Sleeper`] backed by `tokio::time::sleep`. The default for [`crate::DeepL`].
#[derive(Debug, Default, Clone, Copy)]
pub struct TokioSleeper;

impl Sleeper for TokioSleeper {
    fn sleep(&self, dur: Duration) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        Box::pin(tokio::time::sleep(dur))
    }
}

/// Retry policy. Canonical values are shared across the DeepL SDKs and live in
/// the contract-test fixtures' manifest.
#[derive(Debug, Clone)]
pub(crate) struct RetryPolicy {
    pub base_ms: u64,
    pub multiplier: f64,
    pub max_attempts: u32,
    /// Ceiling on a *single* backoff delay (not a total elapsed budget).
    pub per_delay_cap_ms: u64,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            base_ms: 500,
            multiplier: 2.0,
            max_attempts: 5,
            per_delay_cap_ms: 30_000,
        }
    }
}

/// Retry only on rate-limit and server errors; 403/456 and other 4xx are
/// terminal.
fn is_retryable(status: u16) -> bool {
    status == 429 || (500..=599).contains(&status)
}

/// Full-jitter exponential backoff: `rand(0, min(cap, base·mult^attempt))`.
/// A present `Retry-After` takes precedence (capped at `per_delay_cap_ms`).
fn compute_delay(p: &RetryPolicy, attempt: u32, retry_after: Option<Duration>) -> Duration {
    let cap = Duration::from_millis(p.per_delay_cap_ms);
    if let Some(ra) = retry_after {
        return ra.min(cap);
    }
    let exp = p.base_ms as f64 * p.multiplier.powi(attempt as i32);
    let exp_ms = exp.min(p.per_delay_cap_ms as f64) as u64;
    Duration::from_millis(fastrand::u64(0..=exp_ms))
}

/// Parse a `Retry-After` value (delay-seconds or HTTP-date) relative to `now`.
/// Pure + clock-injected so the date path is deterministically testable.
pub(crate) fn retry_after_from(raw: &str, now: SystemTime) -> Option<Duration> {
    let raw = raw.trim();
    if let Ok(secs) = raw.parse::<u64>() {
        return Some(Duration::from_secs(secs));
    }
    let when = httpdate::parse_http_date(raw).ok()?;
    when.duration_since(now).ok()
}

fn parse_retry_after(resp: &reqwest::Response) -> Option<Duration> {
    let raw = resp
        .headers()
        .get(reqwest::header::RETRY_AFTER)?
        .to_str()
        .ok()?;
    retry_after_from(raw, SystemTime::now())
}

/// Run `attempt` with retry on 429/5xx/network per `policy`, sleeping via
/// `sleeper`. Returns the first successful response or the terminal error.
///
/// Note: callers performing a **non-idempotent** request (e.g. document upload,
/// which is billed on acceptance) must NOT route it through this — a retried
/// upload can double-bill.
pub(crate) async fn execute_with_retry<F, Fut>(
    sleeper: &dyn Sleeper,
    policy: &RetryPolicy,
    mut attempt: F,
) -> Result<reqwest::Response, Error>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<reqwest::Response, reqwest::Error>>,
{
    let mut tries = 0u32;
    loop {
        match attempt().await {
            Ok(resp) => {
                let status = resp.status();
                if status.is_success() {
                    return Ok(resp);
                }
                let code = status.as_u16();
                tries += 1;
                if !is_retryable(code) || tries >= policy.max_attempts {
                    let body = resp.text().await.unwrap_or_default();
                    return Err(map_status(code, body));
                }
                let delay = compute_delay(policy, tries - 1, parse_retry_after(&resp));
                sleeper.sleep(delay).await;
            }
            Err(e) => {
                tries += 1;
                if tries >= policy.max_attempts {
                    return Err(Error::network(e));
                }
                let delay = compute_delay(policy, tries - 1, None);
                sleeper.sleep(delay).await;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retry_after_overrides_backoff_and_is_capped() {
        let p = RetryPolicy::default();
        assert_eq!(
            compute_delay(&p, 0, Some(Duration::from_secs(5))),
            Duration::from_secs(5)
        );
        assert_eq!(
            compute_delay(&p, 0, Some(Duration::from_secs(120))),
            Duration::from_millis(p.per_delay_cap_ms)
        );
    }

    #[test]
    fn full_jitter_bounds_and_clamp() {
        let p = RetryPolicy::default();
        let (mut lo, mut hi) = (u64::MAX, 0u64);
        for _ in 0..2000 {
            let d = compute_delay(&p, 0, None);
            assert!(d <= Duration::from_millis(500));
            let ms = d.as_millis() as u64;
            lo = lo.min(ms);
            hi = hi.max(ms);
        }
        assert!(lo < hi, "full jitter should vary across draws");
        // attempt 6: 500·2^6 = 32000 -> clamped to per_delay_cap_ms
        assert!(compute_delay(&p, 6, None) <= Duration::from_millis(30_000));
    }

    #[test]
    fn terminal_statuses_are_not_retryable() {
        assert!(is_retryable(429));
        assert!(is_retryable(503));
        assert!(!is_retryable(403));
        assert!(!is_retryable(456));
        assert!(!is_retryable(400));
    }

    #[test]
    fn parses_retry_after_seconds_and_date() {
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        assert_eq!(retry_after_from("5", now), Some(Duration::from_secs(5)));
        assert_eq!(retry_after_from("  7 ", now), Some(Duration::from_secs(7)));
        assert_eq!(
            retry_after_from("-5", now),
            None,
            "negative seconds rejected"
        );

        let date = httpdate::fmt_http_date(now + Duration::from_secs(60));
        let d = retry_after_from(&date, now).expect("HTTP-date parses");
        assert!(d >= Duration::from_secs(59) && d <= Duration::from_secs(60));
    }
}
