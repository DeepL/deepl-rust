use std::error::Error as StdError;
use std::future::Future;
use std::io;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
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

/// Connection setup and transfer progress seen during one attempt: set by
/// [`PhaseLayer`] around the HTTP client's connector and by streamed bodies,
/// read when the attempt timer fires.
#[derive(Debug, Default)]
pub(crate) struct AttemptPhase {
    connecting: AtomicBool,
    connected: AtomicBool,
    /// When a streamed response body last received data.
    progress: Mutex<Option<Instant>>,
    /// Bytes of the upload ([`ProgressBody`]) the connection has taken.
    upload_taken: AtomicU64,
    /// When the connection last took a chunk of the upload.
    upload_last_taken: Mutex<Option<Instant>>,
}

impl AttemptPhase {
    fn mark_progress(&self) {
        if let Ok(mut progress) = self.progress.lock() {
            *progress = Some(Instant::now());
        }
    }

    fn last_progress(&self) -> Option<Instant> {
        self.progress.lock().ok().and_then(|p| *p)
    }

    /// When the attempt times out, as it stands now.
    fn deadline(&self, start: Instant, timeout: Duration) -> Instant {
        let last_taken = self.upload_last_taken.lock().ok().and_then(|t| *t);
        if let Some(last_taken) = last_taken {
            // The connection takes chunks only as HTTP and kernel send buffers
            // drain, and they can hold MBs; allow them to drain at a slow rate
            // before the wait counts as stalled.
            let buffered = self
                .upload_taken
                .load(Ordering::SeqCst)
                .min(UPLOAD_MAX_BUFFERED);
            let drain = Duration::from_secs_f64(buffered as f64 / UPLOAD_DRAIN_RATE);
            return last_taken.max(start) + timeout + drain;
        }
        self.last_progress().map_or(start, |p| p.max(start)) + timeout
    }

    /// A connection (TCP, proxy tunnel, TLS) was being set up and not finished,
    /// so no request byte was written.
    fn stuck_connecting(&self) -> bool {
        self.connecting.load(Ordering::SeqCst) && !self.connected.load(Ordering::SeqCst)
    }
}

tokio::task_local! {
    static PHASE: Arc<AttemptPhase>;
}

/// Record that the current attempt received body data, which restarts its timer.
pub(crate) fn mark_progress() {
    let _ = PHASE.try_with(|phase| phase.mark_progress());
}

/// Size of the chunks a [`ProgressBody`] hands to the connection.
const UPLOAD_CHUNK: usize = 64 * 1024;

/// Slowest uplink, in bytes per second, an upload is given time for.
const UPLOAD_DRAIN_RATE: f64 = 16.0 * 1024.0;
/// Most of an upload the HTTP write buffer (about 400 KiB) and a kernel send
/// buffer (Linux default maximum 4 MiB) can hold.
const UPLOAD_MAX_BUFFERED: u64 = 4_608 * 1024;

/// A request body sent in chunks that records each chunk the connection takes.
/// The attempt timer then runs from the last chunk taken, plus the time the
/// buffers in front of the network need to drain at [`UPLOAD_DRAIN_RATE`], so
/// a slow upload is not cut while it still moves. Build it inside the attempt
/// (the `build` closure of [`send`]); it is polled on the connection's task.
pub(crate) struct ProgressBody {
    data: bytes::Bytes,
    pos: usize,
    phase: Option<Arc<AttemptPhase>>,
}

impl ProgressBody {
    pub(crate) fn new(data: bytes::Bytes) -> Self {
        Self {
            data,
            pos: 0,
            phase: PHASE.try_with(Arc::clone).ok(),
        }
    }
}

impl http_body::Body for ProgressBody {
    type Data = bytes::Bytes;
    type Error = io::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        _cx: &mut Context<'_>,
    ) -> Poll<Option<Result<http_body::Frame<Self::Data>, Self::Error>>> {
        if self.pos >= self.data.len() {
            return Poll::Ready(None);
        }
        let end = (self.pos + UPLOAD_CHUNK).min(self.data.len());
        let chunk = self.data.slice(self.pos..end);
        if let Some(phase) = &self.phase {
            phase
                .upload_taken
                .fetch_add(chunk.len() as u64, Ordering::SeqCst);
            if let Ok(mut at) = phase.upload_last_taken.lock() {
                *at = Some(Instant::now());
            }
        }
        self.pos = end;
        Poll::Ready(Some(Ok(http_body::Frame::data(chunk))))
    }

    fn is_end_stream(&self) -> bool {
        self.pos >= self.data.len()
    }

    fn size_hint(&self) -> http_body::SizeHint {
        http_body::SizeHint::with_exact((self.data.len() - self.pos) as u64)
    }
}

/// Run one attempt under its timer: `timeout` from the start of the attempt or
/// the last downloaded chunk, longer for an upload ([`AttemptPhase::deadline`]).
/// `None` if it fired.
async fn with_attempt_timer<F: Future>(
    attempt: F,
    timeout: Duration,
    phase: &AttemptPhase,
) -> Option<F::Output> {
    let start = Instant::now();
    let mut attempt = std::pin::pin!(attempt);
    loop {
        let deadline = phase.deadline(start, timeout);
        if deadline <= Instant::now() {
            return None;
        }
        if let Ok(output) =
            tokio::time::timeout_at(tokio::time::Instant::from_std(deadline), &mut attempt).await
        {
            return Some(output);
        }
    }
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

/// An HTTP client error with its whole source chain, for errors that have no
/// `source()` of their own.
pub(crate) fn chain_message(e: &reqwest::Error) -> String {
    let mut message = e.to_string();
    let mut source = StdError::source(e);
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
    Local(Error),
    TimedOut,
}

/// Why reading a successful response failed.
pub(crate) enum ReadError {
    /// The response body failed, e.g. cut off mid-read; retried by the
    /// retry class like any network failure.
    Network(reqwest::Error),
    /// A local failure, such as writing the body to a file; never retried.
    Local(Error),
}

impl From<reqwest::Error> for ReadError {
    fn from(e: reqwest::Error) -> Self {
        ReadError::Network(e)
    }
}

impl From<io::Error> for ReadError {
    fn from(e: io::Error) -> Self {
        ReadError::Local(Error::io(e))
    }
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
            let bytes = resp.bytes().await.map_err(ReadError::Network)?;
            Ok(Body {
                status,
                bytes: bytes.to_vec(),
            })
        }
    })
    .await
}

/// Like [`send`], but hands each successful response to `read`. A network
/// failure of `read` (a body cut off mid-read) is retried like a reset, so
/// `read` must start over on every call; a [`ReadError::Local`] ends the call.
/// Call [`mark_progress`] in `read` while data moves, so a long transfer does
/// not time out.
pub(crate) async fn receive<F, R, Fut, T>(
    sleeper: &dyn Sleeper,
    settings: &RetrySettings,
    class: RetryClass,
    build: F,
    read: R,
) -> Result<T, Error>
where
    F: Fn() -> reqwest::RequestBuilder,
    R: Fn(reqwest::Response) -> Fut,
    Fut: Future<Output = Result<T, ReadError>>,
{
    run(sleeper, settings, class, &build, read).await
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
    Fut: Future<Output = Result<T, ReadError>>,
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
                    Err(ReadError::Network(e)) => Outcome::Network(e),
                    Err(ReadError::Local(e)) => Outcome::Local(e),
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
        let outcome = with_attempt_timer(attempt, attempt_timeout, &phase)
            .await
            .unwrap_or(Outcome::TimedOut);

        let (error, retry) = match outcome {
            Outcome::Done(v) => return Ok(v),
            Outcome::Local(e) => return Err(e),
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
                let e = e.without_url();
                (
                    Error::Connection {
                        message: e.to_string(),
                        should_retry,
                        source: Some(Box::new(e)),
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
                        source: None,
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

    #[tokio::test]
    async fn body_progress_restarts_the_attempt_timer() {
        let phase = AttemptPhase::default();
        let attempt = async {
            for _ in 0..8 {
                tokio::time::sleep(Duration::from_millis(50)).await;
                phase.mark_progress();
            }
            "done"
        };
        let started = Instant::now();
        let output = with_attempt_timer(attempt, Duration::from_millis(150), &phase).await;
        assert_eq!(output, Some("done"));
        assert!(started.elapsed() >= Duration::from_millis(400));
    }

    #[tokio::test]
    async fn the_attempt_timer_runs_from_the_last_progress() {
        let phase = AttemptPhase::default();
        let attempt = async {
            for _ in 0..3 {
                tokio::time::sleep(Duration::from_millis(50)).await;
                phase.mark_progress();
            }
            // Waiting for the response after the body was sent.
            tokio::time::sleep(Duration::from_secs(5)).await;
        };
        let started = Instant::now();
        let output = with_attempt_timer(attempt, Duration::from_millis(200), &phase).await;
        assert_eq!(output, None);
        let elapsed = started.elapsed();
        assert!(
            elapsed >= Duration::from_millis(350) && elapsed < Duration::from_secs(2),
            "{elapsed:?}"
        );
    }

    #[tokio::test]
    async fn the_upload_body_records_each_chunk_taken() {
        use http_body::Body as _;

        let phase = Arc::new(AttemptPhase::default());
        let data = bytes::Bytes::from(vec![7u8; 2 * UPLOAD_CHUNK + 1]);
        let mut body = PHASE.sync_scope(phase.clone(), || ProgressBody::new(data.clone()));
        assert_eq!(body.size_hint().exact(), Some(data.len() as u64));
        let mut sent = Vec::new();
        let waker = std::task::Waker::noop();
        let mut cx = Context::from_waker(waker);
        while let Poll::Ready(Some(frame)) = Pin::new(&mut body).poll_frame(&mut cx) {
            sent.extend_from_slice(&frame.unwrap().into_data().unwrap());
            assert_eq!(phase.upload_taken.load(Ordering::SeqCst), sent.len() as u64);
        }
        assert_eq!(sent, data);
    }

    #[test]
    fn an_upload_gets_time_to_drain_the_buffers() {
        let phase = AttemptPhase::default();
        let start = Instant::now();
        let timeout = Duration::from_secs(1);
        assert_eq!(phase.deadline(start, timeout), start + timeout);

        let taken = start + Duration::from_secs(3);
        *phase.upload_last_taken.lock().unwrap() = Some(taken);
        phase.upload_taken.store(32 * 1024, Ordering::SeqCst);
        assert_eq!(
            phase.deadline(start, timeout),
            taken + timeout + Duration::from_secs(2)
        );

        phase.upload_taken.store(u64::MAX, Ordering::SeqCst);
        let most = Duration::from_secs_f64(UPLOAD_MAX_BUFFERED as f64 / UPLOAD_DRAIN_RATE);
        assert_eq!(phase.deadline(start, timeout), taken + timeout + most);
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
