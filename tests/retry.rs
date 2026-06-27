use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use deepl::{DeepL, Sleeper};
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

/// A [`Sleeper`] that records requested delays instead of waiting, so tests
/// assert attempt count + honored backoff deterministically.
#[derive(Clone, Default)]
struct RecordingSleeper {
    calls: Arc<Mutex<Vec<Duration>>>,
}

impl RecordingSleeper {
    fn delays(&self) -> Vec<Duration> {
        self.calls.lock().unwrap().clone()
    }
}

impl Sleeper for RecordingSleeper {
    fn sleep(&self, dur: Duration) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        self.calls.lock().unwrap().push(dur);
        Box::pin(async {})
    }
}

fn ok_body() -> serde_json::Value {
    serde_json::json!({
        "translations": [{ "text": "Hallo", "detected_source_language": "EN" }]
    })
}

#[tokio::test]
async fn honors_retry_after_then_succeeds() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v2/translate"))
        .respond_with(ResponseTemplate::new(429).insert_header("Retry-After", "5"))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v2/translate"))
        .respond_with(ResponseTemplate::new(200).set_body_json(ok_body()))
        .mount(&server)
        .await;

    let rec = RecordingSleeper::default();
    let client = DeepL::builder("k")
        .server_url(server.uri())
        .sleeper(Arc::new(rec.clone()))
        .build()
        .unwrap();

    let out = client.translate_text(["Hello"], "DE").send().await.unwrap();
    assert_eq!(out[0].text, "Hallo");

    let delays = rec.delays();
    assert_eq!(delays.len(), 1, "exactly one retry");
    assert_eq!(delays[0], Duration::from_secs(5), "Retry-After honored");
}

#[tokio::test]
async fn gives_up_after_max_attempts() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v2/translate"))
        .respond_with(ResponseTemplate::new(429))
        .mount(&server)
        .await;

    let rec = RecordingSleeper::default();
    let client = DeepL::builder("k")
        .server_url(server.uri())
        .sleeper(Arc::new(rec.clone()))
        .build()
        .unwrap();

    let err = client
        .translate_text(["Hello"], "DE")
        .send()
        .await
        .unwrap_err();
    assert!(matches!(err, deepl::Error::TooManyRequests));
    // 5 attempts => 4 backoff sleeps
    assert_eq!(rec.delays().len(), 4);
}

#[tokio::test]
async fn does_not_retry_terminal_403() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v2/translate"))
        .respond_with(ResponseTemplate::new(403))
        .mount(&server)
        .await;

    let rec = RecordingSleeper::default();
    let client = DeepL::builder("bad")
        .server_url(server.uri())
        .sleeper(Arc::new(rec.clone()))
        .build()
        .unwrap();

    let err = client
        .translate_text(["Hello"], "DE")
        .send()
        .await
        .unwrap_err();
    assert!(matches!(err, deepl::Error::Auth));
    assert_eq!(rec.delays().len(), 0, "403 is terminal — no retry");
}

#[tokio::test]
async fn does_not_retry_terminal_456() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v2/translate"))
        .respond_with(ResponseTemplate::new(456))
        .mount(&server)
        .await;

    let rec = RecordingSleeper::default();
    let client = DeepL::builder("k")
        .server_url(server.uri())
        .sleeper(Arc::new(rec.clone()))
        .build()
        .unwrap();

    let err = client
        .translate_text(["Hello"], "DE")
        .send()
        .await
        .unwrap_err();
    assert!(matches!(err, deepl::Error::Quota));
    assert_eq!(rec.delays().len(), 0, "456 (quota) is terminal — no retry");
}

#[tokio::test]
async fn honors_http_date_retry_after() {
    // Retry-After may be an HTTP-date instead of a delay-in-seconds; the client
    // must parse it relative to now and honor it.
    let server = MockServer::start().await;
    let when = std::time::SystemTime::now() + Duration::from_secs(5);
    let http_date = httpdate::fmt_http_date(when);
    Mock::given(method("POST"))
        .and(path("/v2/translate"))
        .respond_with(ResponseTemplate::new(429).insert_header("Retry-After", http_date.as_str()))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v2/translate"))
        .respond_with(ResponseTemplate::new(200).set_body_json(ok_body()))
        .mount(&server)
        .await;

    let rec = RecordingSleeper::default();
    let client = DeepL::builder("k")
        .server_url(server.uri())
        .sleeper(Arc::new(rec.clone()))
        .build()
        .unwrap();

    client.translate_text(["Hello"], "DE").send().await.unwrap();

    let delays = rec.delays();
    assert_eq!(delays.len(), 1, "exactly one retry");
    // ~5s ahead (HTTP-date has 1s resolution; allow for sub-second elapsed).
    assert!(
        delays[0] >= Duration::from_secs(3) && delays[0] <= Duration::from_secs(6),
        "HTTP-date Retry-After honored, got {:?}",
        delays[0]
    );
}

#[tokio::test]
async fn retries_network_errors_then_gives_up() {
    // Point at a closed loopback port: every attempt is a connection error.
    let rec = RecordingSleeper::default();
    let client = DeepL::builder("k")
        .server_url("http://127.0.0.1:9")
        .sleeper(Arc::new(rec.clone()))
        .build()
        .unwrap();

    let err = client
        .translate_text(["Hello"], "DE")
        .send()
        .await
        .unwrap_err();
    assert!(matches!(err, deepl::Error::Network(_)));
    assert_eq!(rec.delays().len(), 4, "5 attempts => 4 backoffs");
}

#[tokio::test]
async fn no_retry_on_first_success() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v2/translate"))
        .respond_with(ResponseTemplate::new(200).set_body_json(ok_body()))
        .mount(&server)
        .await;

    let rec = RecordingSleeper::default();
    let client = DeepL::builder("k")
        .server_url(server.uri())
        .sleeper(Arc::new(rec.clone()))
        .build()
        .unwrap();

    client.translate_text(["Hello"], "DE").send().await.unwrap();
    assert_eq!(rec.delays().len(), 0, "happy path performs no backoff");
}

#[tokio::test]
async fn sends_redacted_key_as_auth_header() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v2/translate"))
        .and(header("Authorization", "DeepL-Auth-Key test-key:fx"))
        .respond_with(ResponseTemplate::new(200).set_body_json(ok_body()))
        .mount(&server)
        .await;

    let client = DeepL::builder("test-key:fx")
        .server_url(server.uri())
        .build()
        .unwrap();
    // Succeeds only if the exact header value reached the server.
    client.translate_text(["Hello"], "DE").send().await.unwrap();
}

#[tokio::test]
async fn retries_5xx_with_full_jitter_within_cap() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v2/translate"))
        .respond_with(ResponseTemplate::new(503))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v2/translate"))
        .respond_with(ResponseTemplate::new(200).set_body_json(ok_body()))
        .mount(&server)
        .await;

    let rec = RecordingSleeper::default();
    let client = DeepL::builder("k")
        .server_url(server.uri())
        .sleeper(Arc::new(rec.clone()))
        .build()
        .unwrap();

    client.translate_text(["Hello"], "DE").send().await.unwrap();

    let delays = rec.delays();
    assert_eq!(delays.len(), 1);
    // attempt 0: cap = base = 500ms, full jitter => [0, 500ms]
    assert!(delays[0] <= Duration::from_millis(500));
}
