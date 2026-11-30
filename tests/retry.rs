//! Retries, backoff, timeouts and error mapping.

use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use deepl::{DeepLClient, DeepLClientBuilder, Error, Sleeper, SpokenTermsEntries};
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

/// Records requested waits, and when they were requested, instead of waiting.
#[derive(Clone, Default)]
struct RecordingSleeper {
    calls: Arc<Mutex<Vec<(Instant, Duration)>>>,
}

impl RecordingSleeper {
    fn delays(&self) -> Vec<Duration> {
        self.calls.lock().unwrap().iter().map(|c| c.1).collect()
    }

    /// The full backoff waits of a call started at `start`. The client sleeps
    /// only for what is left of a wait after the attempt, so the attempt's time
    /// (from the previous wake-up to this sleep) is added back.
    fn backoff_waits(&self, start: Instant) -> Vec<Duration> {
        let mut attempt_start = start;
        let mut waits = Vec::new();
        for &(at, dur) in self.calls.lock().unwrap().iter() {
            waits.push(dur + (at - attempt_start));
            attempt_start = at;
        }
        waits
    }
}

impl Sleeper for RecordingSleeper {
    fn sleep(&self, dur: Duration) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        self.calls.lock().unwrap().push((Instant::now(), dur));
        Box::pin(async {})
    }
}

fn builder(url: &str, sleeper: &RecordingSleeper) -> DeepLClientBuilder {
    DeepLClient::builder("k")
        .server_url(url)
        .sleeper(Arc::new(sleeper.clone()))
}

fn usage_body() -> serde_json::Value {
    json!({ "character_count": 1, "character_limit": 100 })
}

fn style_rule_body() -> serde_json::Value {
    json!({
        "style_id": "s1", "name": "n", "language": "en", "version": 1,
        "creation_time": "2025-01-01T00:00:00Z", "updated_time": "2025-01-01T00:00:00Z"
    })
}

async fn requests(server: &MockServer) -> usize {
    server.received_requests().await.unwrap().len()
}

/// `actual` is the reconstructed wait, which may exceed the real one by the
/// few microseconds between a wake-up and the next attempt's start.
fn assert_within(actual: Duration, base_ms: f64, jitter: f64) {
    let lo = Duration::from_secs_f64(base_ms * (1.0 - jitter) / 1000.0);
    let hi = Duration::from_secs_f64(base_ms * (1.0 + jitter) / 1000.0 + 0.005);
    assert!(
        actual >= lo && actual <= hi,
        "wait {actual:?} not within {lo:?}..={hi:?}"
    );
}

#[tokio::test]
async fn backoff_waits_one_second_then_grows_by_1_6_with_jitter() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v2/usage"))
        // Slow attempts: the client sleeps only the rest of each wait.
        .respond_with(ResponseTemplate::new(503).set_delay(Duration::from_millis(200)))
        .up_to_n_times(3)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v2/usage"))
        .respond_with(ResponseTemplate::new(200).set_body_json(usage_body()))
        .mount(&server)
        .await;

    let rec = RecordingSleeper::default();
    let client = builder(&server.uri(), &rec).build().unwrap();
    let start = Instant::now();
    client.get_usage().await.unwrap();

    let delays = rec.backoff_waits(start);
    assert_eq!(delays.len(), 3);
    assert_within(delays[0], 1000.0, 0.0);
    assert_within(delays[1], 1600.0, 0.23);
    assert_within(delays[2], 2560.0, 0.23);
}

#[tokio::test]
async fn retry_after_is_ignored() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v2/usage"))
        .respond_with(ResponseTemplate::new(429).insert_header("Retry-After", "30"))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v2/usage"))
        .respond_with(ResponseTemplate::new(200).set_body_json(usage_body()))
        .mount(&server)
        .await;

    let rec = RecordingSleeper::default();
    let client = builder(&server.uri(), &rec).build().unwrap();
    let start = Instant::now();
    client.get_usage().await.unwrap();
    assert_within(rec.backoff_waits(start)[0], 1000.0, 0.0);
}

#[tokio::test]
async fn default_max_retries_is_five_retries_after_the_first_attempt() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v2/usage"))
        .respond_with(ResponseTemplate::new(429).set_body_json(json!({"message": "slow down"})))
        .mount(&server)
        .await;

    let rec = RecordingSleeper::default();
    let err = builder(&server.uri(), &rec)
        .build()
        .unwrap()
        .get_usage()
        .await
        .unwrap_err();

    assert_eq!(requests(&server).await, 6);
    assert!(matches!(&err, Error::TooManyRequests { message, .. } if message == "slow down"));
    assert_eq!(err.status(), Some(429));
    assert!(err.should_retry());
}

#[tokio::test]
async fn max_retries_limits_the_retries() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v2/usage"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&server)
        .await;

    let rec = RecordingSleeper::default();
    let client = builder(&server.uri(), &rec).max_retries(2).build().unwrap();
    let err = client.get_usage().await.unwrap_err();
    assert_eq!(requests(&server).await, 3);
    assert!(matches!(
        err,
        Error::Api {
            status: Some(500),
            should_retry: true,
            ..
        }
    ));

    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v2/usage"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&server)
        .await;
    let client = builder(&server.uri(), &rec).max_retries(0).build().unwrap();
    client.get_usage().await.unwrap_err();
    assert_eq!(requests(&server).await, 1);
}

#[tokio::test]
async fn each_status_maps_to_its_error_and_keeps_the_api_message() {
    type Case = (u16, fn(&Error) -> bool, bool);
    let cases: [Case; 8] = [
        (
            400,
            |e| {
                matches!(
                    e,
                    Error::Api {
                        status: Some(400),
                        ..
                    }
                )
            },
            false,
        ),
        (
            401,
            |e| matches!(e, Error::Authorization { status: 401, .. }),
            false,
        ),
        (
            403,
            |e| matches!(e, Error::Authorization { status: 403, .. }),
            false,
        ),
        (404, |e| matches!(e, Error::NotFound { .. }), false),
        (429, |e| matches!(e, Error::TooManyRequests { .. }), true),
        (456, |e| matches!(e, Error::QuotaExceeded { .. }), false),
        (
            503,
            |e| {
                matches!(
                    e,
                    Error::Api {
                        status: Some(503),
                        ..
                    }
                )
            },
            true,
        ),
        (
            529,
            |e| {
                matches!(
                    e,
                    Error::Api {
                        status: Some(529),
                        ..
                    }
                )
            },
            true,
        ),
    ];
    for (status, is_variant, should_retry) in cases {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/v2/usage"))
            .respond_with(
                ResponseTemplate::new(status)
                    .set_body_json(json!({"message": "API says no", "detail": "because"})),
            )
            .mount(&server)
            .await;
        let rec = RecordingSleeper::default();
        let err = builder(&server.uri(), &rec)
            .max_retries(0)
            .build()
            .unwrap()
            .get_usage()
            .await
            .unwrap_err();
        assert!(is_variant(&err), "HTTP {status}: {err:?}");
        assert_eq!(err.status(), Some(status));
        assert_eq!(err.should_retry(), should_retry, "HTTP {status}");
        assert!(
            err.to_string().contains("API says no, detail: because"),
            "HTTP {status}: {err}"
        );
    }
}

#[tokio::test]
async fn a_response_that_does_not_parse_is_an_api_error() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v2/usage"))
        .respond_with(ResponseTemplate::new(200).set_body_string("not json"))
        .mount(&server)
        .await;
    let rec = RecordingSleeper::default();
    let err = builder(&server.uri(), &rec)
        .build()
        .unwrap()
        .get_usage()
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        Error::Api {
            status: None,
            should_retry: false,
            ..
        }
    ));
    assert_eq!(requests(&server).await, 1);
}

#[tokio::test]
async fn creates_retry_429_but_not_5xx() {
    // A 5xx means the server got the create, so repeating it is not safe.
    for create_path in [
        "/v3/style_rules",
        "/v3/style_rules/s1/custom_instructions",
        "/v3/style_profiles",
        "/v3/spoken-terms",
        "/v3/translation_memories/import",
        "/v3/translation_memories/tm1/export",
    ] {
        for (status, expected, should_retry) in [(429, 3, true), (503, 1, false)] {
            let server = MockServer::start().await;
            Mock::given(method("POST"))
                .and(path(create_path))
                .respond_with(ResponseTemplate::new(status))
                .mount(&server)
                .await;
            let rec = RecordingSleeper::default();
            let client = builder(&server.uri(), &rec).max_retries(2).build().unwrap();
            let err = match create_path {
                "/v3/style_rules" => client.create_style_rule("n", "en").send().await.map(|_| ()),
                "/v3/style_profiles" => client.create_style_profile("n").send().await.map(|_| ()),
                "/v3/spoken-terms" => client
                    .create_spoken_terms("n", [SpokenTermsEntries::new("en", ["DeepL"])])
                    .send()
                    .await
                    .map(|_| ()),
                "/v3/translation_memories/import" => client
                    .create_translation_memory_import("tm.tmx", 1)
                    .send()
                    .await
                    .map(|_| ()),
                "/v3/translation_memories/tm1/export" => client
                    .create_translation_memory_export("tm1")
                    .await
                    .map(|_| ()),
                _ => client
                    .create_style_rule_custom_instruction("s1", "l", "p")
                    .send()
                    .await
                    .map(|_| ()),
            }
            .unwrap_err();
            let label = format!("{create_path}: HTTP {status}");
            assert_eq!(requests(&server).await, expected, "{label}");
            assert_eq!(err.status(), Some(status), "{label}");
            assert_eq!(err.should_retry(), should_retry, "{label}");
        }
    }
}

#[tokio::test]
async fn attempt_timeout_applies_per_attempt() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v2/usage"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(usage_body())
                .set_delay(Duration::from_secs(3)),
        )
        .mount(&server)
        .await;

    let rec = RecordingSleeper::default();
    let err = builder(&server.uri(), &rec)
        .timeout(Duration::from_millis(100))
        .max_retries(1)
        .build()
        .unwrap()
        .get_usage()
        .await
        .unwrap_err();
    assert_eq!(requests(&server).await, 2);
    assert!(matches!(
        err,
        Error::Connection {
            should_retry: true,
            ..
        }
    ));
}

#[tokio::test]
async fn attempt_may_run_until_the_backoff_deadline() {
    // The first backoff is 1 s, so a 100 ms timeout still lets a 300 ms answer through.
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v2/usage"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(usage_body())
                .set_delay(Duration::from_millis(300)),
        )
        .mount(&server)
        .await;

    let rec = RecordingSleeper::default();
    builder(&server.uri(), &rec)
        .timeout(Duration::from_millis(100))
        .build()
        .unwrap()
        .get_usage()
        .await
        .unwrap();
    assert_eq!(requests(&server).await, 1);
}

#[tokio::test]
async fn a_create_that_timed_out_after_sending_is_not_retried() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v3/style_rules"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(style_rule_body())
                .set_delay(Duration::from_secs(3)),
        )
        .mount(&server)
        .await;

    let rec = RecordingSleeper::default();
    let err = builder(&server.uri(), &rec)
        .timeout(Duration::from_millis(100))
        .build()
        .unwrap()
        .create_style_rule("n", "en")
        .send()
        .await
        .unwrap_err();
    assert_eq!(requests(&server).await, 1);
    assert!(matches!(
        err,
        Error::Connection {
            should_retry: false,
            ..
        }
    ));
}

/// What a raw TCP test server does with each connection.
#[derive(Clone, Copy)]
enum Behaviour {
    /// Read the request, then close without answering.
    ResetAfterRequest,
    /// Answer with a body shorter than its Content-Length, then close.
    CutOffBody,
    /// Answer HTTP 400 with a body shorter than its Content-Length, then close.
    CutOffErrorBody,
    /// Answer every request with a plain-HTTP 200 (a TLS client sees garbage).
    PlainHttp,
    /// Answer CONNECT with 407, as a proxy that wants credentials.
    ProxyAuthRequired,
    /// Read the request and never answer.
    Hang,
}

/// A local TCP server; returns its address and the number of accepted connections.
async fn raw_server(behaviour: Behaviour) -> (String, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let count = Arc::new(AtomicUsize::new(0));
    let counter = count.clone();
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                return;
            };
            counter.fetch_add(1, Ordering::SeqCst);
            tokio::spawn(async move {
                let mut buf = vec![0u8; 65536];
                let _ = socket.read(&mut buf).await;
                if let Behaviour::Hang = behaviour {
                    tokio::time::sleep(Duration::from_secs(60)).await;
                    return;
                }
                let answer: &[u8] = match behaviour {
                    Behaviour::Hang => b"",
                    Behaviour::ResetAfterRequest => b"",
                    Behaviour::CutOffBody => {
                        b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 100\r\n\r\n{\"char"
                    }
                    Behaviour::CutOffErrorBody => {
                        b"HTTP/1.1 400 Bad Request\r\nContent-Length: 100\r\n\r\nabc"
                    }
                    Behaviour::PlainHttp => {
                        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}"
                    }
                    Behaviour::ProxyAuthRequired => {
                        b"HTTP/1.1 407 Proxy Authentication Required\r\nContent-Length: 0\r\n\r\n"
                    }
                };
                let _ = socket.write_all(answer).await;
                let _ = socket.shutdown().await;
            });
        }
    });
    (addr, count)
}

/// An address nothing listens on.
async fn closed_port() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    listener.local_addr().unwrap().to_string()
}

#[tokio::test]
async fn refused_connections_are_retried_also_for_creates() {
    let addr = closed_port().await;
    let rec = RecordingSleeper::default();
    let err = builder(&format!("http://{addr}"), &rec)
        .max_retries(2)
        .build()
        .unwrap()
        .create_style_rule("n", "en")
        .send()
        .await
        .unwrap_err();
    assert_eq!(rec.delays().len(), 2);
    assert!(
        matches!(
            err,
            Error::Connection {
                should_retry: true,
                ..
            }
        ),
        "{err:?}"
    );
    assert_eq!(err.status(), None);
}

#[tokio::test]
async fn a_connection_failure_keeps_its_cause_without_the_url() {
    let addr = closed_port().await;
    let rec = RecordingSleeper::default();
    let err = builder(&format!("http://{addr}"), &rec)
        .max_retries(0)
        .build()
        .unwrap()
        .get_usage()
        .await
        .unwrap_err();
    let Error::Connection {
        cause: Some(cause), ..
    } = &err
    else {
        panic!("expected Connection with a cause, got {err:?}")
    };
    // The message already has the chain, so source() must not repeat it.
    assert!(std::error::Error::source(&err).is_none());
    assert!(err.to_string().contains(&cause.to_string()), "{err}");
    let mut chain = String::new();
    let mut cause: Option<&(dyn std::error::Error + 'static)> = Some(cause.as_ref());
    while let Some(c) = cause {
        chain.push_str(&format!("{c} | {c:?}\n"));
        cause = c.source();
    }
    assert!(!chain.contains("/v2/usage"), "{chain}");
}

#[tokio::test]
async fn a_reset_after_sending_is_retried_except_for_creates() {
    let (addr, count) = raw_server(Behaviour::ResetAfterRequest).await;
    let rec = RecordingSleeper::default();
    let client = builder(&format!("http://{addr}"), &rec)
        .max_retries(2)
        .build()
        .unwrap();

    let err = client.get_usage().await.unwrap_err();
    assert_eq!(count.load(Ordering::SeqCst), 3);
    assert!(
        matches!(
            err,
            Error::Connection {
                should_retry: true,
                ..
            }
        ),
        "{err:?}"
    );

    count.store(0, Ordering::SeqCst);
    let err = client
        .create_style_rule("n", "en")
        .send()
        .await
        .unwrap_err();
    assert_eq!(count.load(Ordering::SeqCst), 1);
    assert!(
        matches!(
            err,
            Error::Connection {
                should_retry: false,
                ..
            }
        ),
        "{err:?}"
    );
}

#[tokio::test]
async fn a_cut_off_body_is_retried_except_for_creates_and_stays_retryable() {
    let (addr, count) = raw_server(Behaviour::CutOffBody).await;
    let rec = RecordingSleeper::default();
    let client = builder(&format!("http://{addr}"), &rec)
        .max_retries(1)
        .build()
        .unwrap();

    let err = client.get_usage().await.unwrap_err();
    assert_eq!(count.load(Ordering::SeqCst), 2);
    assert!(
        matches!(
            err,
            Error::Connection {
                should_retry: true,
                ..
            }
        ),
        "{err:?}"
    );

    count.store(0, Ordering::SeqCst);
    let err = client
        .create_style_rule("n", "en")
        .send()
        .await
        .unwrap_err();
    assert_eq!(count.load(Ordering::SeqCst), 1);
    assert!(
        matches!(
            err,
            Error::Connection {
                should_retry: true,
                ..
            }
        ),
        "{err:?}"
    );
}

#[tokio::test]
async fn a_cut_off_error_body_is_a_connection_failure() {
    let (addr, count) = raw_server(Behaviour::CutOffErrorBody).await;
    let rec = RecordingSleeper::default();
    let client = builder(&format!("http://{addr}"), &rec)
        .max_retries(1)
        .build()
        .unwrap();

    let err = client.get_usage().await.unwrap_err();
    assert_eq!(count.load(Ordering::SeqCst), 2);
    assert!(
        matches!(
            err,
            Error::Connection {
                should_retry: true,
                ..
            }
        ),
        "{err:?}"
    );

    count.store(0, Ordering::SeqCst);
    let err = client
        .create_style_rule("n", "en")
        .send()
        .await
        .unwrap_err();
    assert_eq!(count.load(Ordering::SeqCst), 1);
    assert!(
        matches!(
            err,
            Error::Connection {
                should_retry: true,
                ..
            }
        ),
        "{err:?}"
    );
}

#[tokio::test]
async fn tls_errors_are_not_retried() {
    let (addr, count) = raw_server(Behaviour::PlainHttp).await;
    let rec = RecordingSleeper::default();
    let err = builder(&format!("https://{addr}"), &rec)
        .build()
        .unwrap()
        .get_usage()
        .await
        .unwrap_err();
    assert_eq!(count.load(Ordering::SeqCst), 1);
    assert!(rec.delays().is_empty());
    assert!(
        matches!(
            err,
            Error::Connection {
                should_retry: false,
                ..
            }
        ),
        "{err:?}"
    );
}

#[tokio::test]
async fn a_proxy_error_answer_is_not_retried() {
    let (addr, count) = raw_server(Behaviour::ProxyAuthRequired).await;
    let rec = RecordingSleeper::default();
    let err = builder("https://api.deepl.com", &rec)
        .proxy(format!("http://{addr}"))
        .build()
        .unwrap()
        .get_usage()
        .await
        .unwrap_err();
    assert_eq!(count.load(Ordering::SeqCst), 1);
    assert!(
        matches!(
            err,
            Error::Connection {
                should_retry: false,
                ..
            }
        ),
        "{err:?}"
    );
}

#[tokio::test]
async fn an_unreachable_proxy_is_retried() {
    let addr = closed_port().await;
    let rec = RecordingSleeper::default();
    let err = builder("https://api.deepl.com", &rec)
        .proxy(format!("http://{addr}"))
        .max_retries(1)
        .build()
        .unwrap()
        .create_style_rule("n", "en")
        .send()
        .await
        .unwrap_err();
    assert_eq!(rec.delays().len(), 1);
    assert!(
        matches!(
            err,
            Error::Connection {
                should_retry: true,
                ..
            }
        ),
        "{err:?}"
    );
}

#[tokio::test]
async fn a_proxy_closing_before_answering_connect_is_retried_also_for_creates() {
    let (addr, count) = raw_server(Behaviour::ResetAfterRequest).await;
    let rec = RecordingSleeper::default();
    let err = builder("https://api.deepl.com", &rec)
        .proxy(format!("http://{addr}"))
        .max_retries(2)
        .build()
        .unwrap()
        .create_style_rule("n", "en")
        .send()
        .await
        .unwrap_err();
    assert_eq!(count.load(Ordering::SeqCst), 3);
    assert!(
        matches!(
            err,
            Error::Connection {
                should_retry: true,
                ..
            }
        ),
        "{err:?}"
    );
}

#[tokio::test]
async fn a_create_whose_connect_hangs_is_retried() {
    // The proxy never answers CONNECT, so the attempt timer fires while connecting.
    // Each attempt runs until its backoff deadline (1 s, then about 1.6 s).
    let (addr, count) = raw_server(Behaviour::Hang).await;
    let start = std::time::Instant::now();
    let rec = RecordingSleeper::default();
    let err = builder("https://api.deepl.com", &rec)
        .proxy(format!("http://{addr}"))
        .timeout(Duration::from_millis(100))
        .max_retries(1)
        .build()
        .unwrap()
        .create_style_rule("n", "en")
        .send()
        .await
        .unwrap_err();
    let elapsed = start.elapsed();
    assert!(elapsed >= Duration::from_millis(1900), "{elapsed:?}");
    assert_eq!(count.load(Ordering::SeqCst), 2);
    assert!(
        matches!(
            err,
            Error::Connection {
                should_retry: true,
                ..
            }
        ),
        "{err:?}"
    );
}
