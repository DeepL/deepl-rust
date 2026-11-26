use std::error::Error as StdError;
use std::future::Future;
use std::io;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use crate::error::{from_response, Error};

/// Injectable sleep, so retry and polling waits are deterministic in tests.
///
/// Production uses [`TokioSleeper`] (`tokio::time::sleep`); tests inject a
/// recorder to assert the waits without waiting.
pub trait Sleeper: Send + Sync {
    /// Sleep for `dur`.
    fn sleep(&self, dur: Duration) -> Pin<Box<dyn Future<Output = ()> + Send + '_>>;
}

/// [`Sleeper`] backed by `tokio::time::sleep`. The default for [`crate::DeepLClient`].
#[derive(Debug, Default, Clone, Copy)]
pub struct TokioSleeper;

impl Sleeper for TokioSleeper {
    fn sleep(&self, dur: Duration) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        Box::pin(tokio::time::sleep(dur))
    }
}

const BACKOFF_INITIAL: Duration = Duration::from_secs(1);
const BACKOFF_MAX: Duration = Duration::from_secs(120);
const BACKOFF_MULTIPLIER: f64 = 1.6;
const BACKOFF_JITTER: f64 = 0.23;

/// Exponential backoff: the first wait is 1 s without jitter, each next one
/// `min(previous × 1.6, 120 s)` with ±23 % jitter.
#[derive(Debug)]
pub(crate) struct Backoff {
    base: Duration,
    retries: u32,
}

impl Backoff {
    pub(crate) fn new() -> Self {
        Self {
            base: BACKOFF_INITIAL,
            retries: 0,
        }
    }

    /// The next wait; `unit` is a random value in `[0, 1)`.
    pub(crate) fn next_wait(&mut self, unit: f64) -> Duration {
        let wait = if self.retries == 0 {
            self.base
        } else {
            self.base = self.base.mul_f64(BACKOFF_MULTIPLIER).min(BACKOFF_MAX);
            self.base.mul_f64(1.0 + BACKOFF_JITTER * (2.0 * unit - 1.0))
        };
        self.retries += 1;
        wait
    }
}

/// Connection setup seen during one attempt: set by [`PhaseLayer`] around the
/// HTTP client's connector, read when the attempt timer fires.
#[derive(Debug, Default)]
struct AttemptPhase {
    connecting: AtomicBool,
    connected: AtomicBool,
}

impl AttemptPhase {
    /// A connection (TCP, proxy tunnel, TLS) was being set up and not finished,
    /// so no request byte was written.
    fn stuck_connecting(&self) -> bool {
        self.connecting.load(Ordering::SeqCst) && !self.connected.load(Ordering::SeqCst)
    }
}

tokio::task_local! {
    static PHASE: Arc<AttemptPhase>;
}

/// Records on the current attempt when a new connection starts and when it is
/// ready, so a timeout during connection setup counts as "request not sent".
#[derive(Debug, Clone, Copy)]
pub(crate) struct PhaseLayer;

impl<S> tower_layer::Layer<S> for PhaseLayer {
    type Service = PhaseService<S>;

    fn layer(&self, inner: S) -> Self::Service {
        PhaseService { inner }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct PhaseService<S> {
    inner: S,
}

impl<S, Req> tower_service::Service<Req> for PhaseService<S>
where
    S: tower_service::Service<Req>,
    S::Future: Send + 'static,
{
    type Response = S::Response;
    type Error = S::Error;
    type Future = Pin<Box<dyn Future<Output = Result<S::Response, S::Error>> + Send>>;

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.inner.poll_ready(cx)
    }

    fn call(&mut self, req: Req) -> Self::Future {
        let phase = PHASE.try_with(Arc::clone).ok();
        if let Some(phase) = &phase {
            phase.connecting.store(true, Ordering::SeqCst);
        }
        let connecting = self.inner.call(req);
        Box::pin(async move {
            let result = connecting.await;
            if let (Ok(_), Some(phase)) = (&result, phase) {
                phase.connected.store(true, Ordering::SeqCst);
            }
            result
        })
    }
}

/// Which failures a call may retry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RetryClass {
    /// Reads, updates, deletes and text calls: 429, 5xx and transient network
    /// failures.
    Full,
    /// Calls that create a resource: only 429 and failures before the request
    /// was written.
    Create,
}

/// How a network failure relates to the request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Failure {
    /// Before the first request byte was written; transient.
    Unsent,
    /// After the request was written (reset, read timeout).
    Sent,
    /// The response body was cut off mid-read.
    BodyCutOff,
    /// Never retried: TLS, a proxy's error answer, or an invalid request.
    Fatal,
}

/// Classify a reqwest failure by the phase it happened in, walking the source
/// chain rather than matching error text.
fn classify(e: &reqwest::Error) -> Failure {
    if e.is_connect() {
        if e.is_timeout() {
            return Failure::Unsent;
        }
        // TLS failures surface as `InvalidData` I/O errors (rustls) or carry no
        // I/O error at all (native-tls). A proxy's non-2xx answer to CONNECT
        // carries no I/O error either.
        let kinds = io_kinds(e);
        if kinds.contains(&io::ErrorKind::InvalidData) {
            return Failure::Fatal;
        }
        if kinds.is_empty() {
            return if proxy_closed_before_answering(e) {
                Failure::Unsent
            } else {
                Failure::Fatal
            };
        }
        return Failure::Unsent;
    }
    if e.is_body() || e.is_decode() {
        return Failure::BodyCutOff;
    }
    if e.is_timeout() || e.is_request() {
        return Failure::Sent;
    }
    Failure::Fatal
}

/// hyper-util reports a proxy that closed the connection before answering
/// CONNECT with a private error type that has no source; its message is the
/// only thing that sets it apart from the proxy's error answers (407 and other
/// non-2xx), which must not be retried.
const PROXY_EOF_MESSAGE: &str = "tunnel error: unexpected end of file";

fn proxy_closed_before_answering(e: &(dyn StdError + 'static)) -> bool {
    let mut leaf = e;
    while let Some(source) = leaf.source() {
        leaf = source;
    }
    leaf.to_string() == PROXY_EOF_MESSAGE
}

/// The kinds of every I/O error below `e`, including I/O errors wrapped in
/// other I/O errors (`io::Error::source` skips those).
fn io_kinds(e: &(dyn StdError + 'static)) -> Vec<io::ErrorKind> {
    let mut kinds = Vec::new();
    if let Some(source) = e.source() {
        collect_io_kinds(source, &mut kinds);
    }
    kinds
}

fn collect_io_kinds(err: &(dyn StdError + 'static), kinds: &mut Vec<io::ErrorKind>) {
    if let Some(io) = err.downcast_ref::<io::Error>() {
        kinds.push(io.kind());
        if let Some(inner) = io.get_ref() {
            collect_io_kinds(inner, kinds);
            return;
        }
    }
    if let Some(source) = err.source() {
        collect_io_kinds(source, kinds);
    }
}

/// The message of a network failure: the whole source chain, without the URL.
fn chain_message(e: reqwest::Error) -> String {
    let e = e.without_url();
    let mut message = e.to_string();
    let mut source = StdError::source(&e);
    while let Some(err) = source {
        message.push_str(": ");
        message.push_str(&err.to_string());
        source = err.source();
    }
    message
}

/// Settings shared by every request of a client.
#[derive(Debug, Clone)]
pub(crate) struct RetrySettings {
    pub max_retries: u32,
    pub timeout: Duration,
}

/// A successful response with its body read in full.
pub(crate) struct Body {
    pub status: u16,
    pub bytes: Vec<u8>,
}

enum Outcome<T> {
    Done(T),
    Status(u16, Vec<u8>),
    Network(reqwest::Error),
    TimedOut,
}

/// Send the request built by `build` until it succeeds or a failure is final.
/// With `read_body`, the response body is read inside the attempt, so a body
/// cut off mid-read is retried like a reset.
pub(crate) async fn send<F>(
    sleeper: &dyn Sleeper,
    settings: &RetrySettings,
    class: RetryClass,
    build: F,
) -> Result<Body, Error>
where
    F: Fn() -> reqwest::RequestBuilder,
{
    run(sleeper, settings, class, &build, |resp| {
        let status = resp.status().as_u16();
        async move {
            let bytes = resp.bytes().await?;
            Ok(Body {
                status,
                bytes: bytes.to_vec(),
            })
        }
    })
    .await
}

/// Like [`send`], but hands back the response for streaming instead of reading
/// its body.
pub(crate) async fn send_streaming<F>(
    sleeper: &dyn Sleeper,
    settings: &RetrySettings,
    class: RetryClass,
    build: F,
) -> Result<reqwest::Response, Error>
where
    F: Fn() -> reqwest::RequestBuilder,
{
    run(
        sleeper,
        settings,
        class,
        &build,
        |resp| async move { Ok(resp) },
    )
    .await
}

async fn run<F, R, Fut, T>(
    sleeper: &dyn Sleeper,
    settings: &RetrySettings,
    class: RetryClass,
    build: &F,
    read: R,
) -> Result<T, Error>
where
    F: Fn() -> reqwest::RequestBuilder,
    R: Fn(reqwest::Response) -> Fut,
    Fut: Future<Output = Result<T, reqwest::Error>>,
{
    let mut backoff = Backoff::new();
    let mut retries = 0u32;
    loop {
        let wait = backoff.next_wait(fastrand::f64());
        let deadline = Instant::now() + wait;
        // The attempt may run until the backoff deadline if that is later.
        let attempt_timeout = settings.timeout.max(wait);
        let phase = Arc::new(AttemptPhase::default());
        let attempt = PHASE.scope(phase.clone(), async {
            match build().send().await {
                Ok(resp) if resp.status().is_success() => match read(resp).await {
                    Ok(v) => Outcome::Done(v),
                    Err(e) => Outcome::Network(e),
                },
                Ok(resp) => {
                    let status = resp.status().as_u16();
                    match resp.bytes().await {
                        Ok(body) => Outcome::Status(status, body.to_vec()),
                        Err(e) => Outcome::Network(e),
                    }
                }
                Err(e) => Outcome::Network(e),
            }
        });
        let outcome = tokio::time::timeout(attempt_timeout, attempt)
            .await
            .unwrap_or(Outcome::TimedOut);

        let (error, retry) = match outcome {
            Outcome::Done(v) => return Ok(v),
            Outcome::Status(status, body) => {
                let retry = status == 429 || (class == RetryClass::Full && status >= 500);
                (
                    from_response(status, &body, class == RetryClass::Full),
                    retry,
                )
            }
            Outcome::Network(e) => {
                let failure = classify(&e);
                let retry = match failure {
                    Failure::Unsent => true,
                    Failure::Sent | Failure::BodyCutOff => class == RetryClass::Full,
                    Failure::Fatal => false,
                };
                let should_retry = retry || failure == Failure::BodyCutOff;
                (
                    Error::Connection {
                        message: chain_message(e),
                        should_retry,
                    },
                    retry,
                )
            }
            Outcome::TimedOut => {
                let retry = class == RetryClass::Full || phase.stuck_connecting();
                (
                    Error::Connection {
                        message: format!(
                            "request timed out after {} ms",
                            attempt_timeout.as_millis()
                        ),
                        should_retry: retry,
                    },
                    retry,
                )
            }
        };
        if !retry || retries >= settings.max_retries {
            return Err(error);
        }
        retries += 1;
        sleeper
            .sleep(deadline.saturating_duration_since(Instant::now()))
            .await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_wait_is_one_second_without_jitter() {
        let mut b = Backoff::new();
        assert_eq!(b.next_wait(0.0), Duration::from_secs(1));
    }

    #[test]
    fn waits_grow_by_1_6_with_23_percent_jitter() {
        let mut lo = Backoff::new();
        let mut mid = Backoff::new();
        let mut hi = Backoff::new();
        lo.next_wait(0.0);
        mid.next_wait(0.5);
        hi.next_wait(1.0);
        assert_eq!(mid.next_wait(0.5), Duration::from_millis(1600));
        assert_eq!(lo.next_wait(0.0), Duration::from_millis(1600).mul_f64(0.77));
        assert_eq!(hi.next_wait(1.0), Duration::from_millis(1600).mul_f64(1.23));
        assert_eq!(mid.next_wait(0.5), Duration::from_millis(2560));
    }

    #[test]
    fn jitter_applies_to_each_wait_never_to_the_base() {
        let mut b = Backoff::new();
        assert_eq!(b.next_wait(0.0), Duration::from_secs(1));
        assert_eq!(b.next_wait(0.0), Duration::from_millis(1600).mul_f64(0.77));
        assert_eq!(b.next_wait(1.0), Duration::from_millis(2560).mul_f64(1.23));
        assert_eq!(
            b.next_wait(0.0),
            Duration::from_micros(4_096_000).mul_f64(0.77)
        );
    }

    #[test]
    fn base_is_capped_at_120_seconds() {
        let mut b = Backoff::new();
        let mut last = Duration::ZERO;
        for _ in 0..20 {
            last = b.next_wait(0.5);
        }
        assert_eq!(last, Duration::from_secs(120));
        assert_eq!(b.next_wait(1.0), Duration::from_secs(120).mul_f64(1.23));
    }
}
