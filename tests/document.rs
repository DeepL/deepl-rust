//! Document-translation contract tests: a full upload -> poll -> stream-download
//! round trip against wiremock (the real HTTP path), driven by the shared
//! fixtures. This is the live-wiring counterpart to the Haskell SDK's hermetic
//! poll-FSM / streaming tests.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use deepl::{DeepL, DocStatus, DocumentUpload, Sleeper};
use serde_json::Value;
use wiremock::matchers::{body_json, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const INDEX: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/index.json"));

fn fixtures() -> Value {
    serde_json::from_str(INDEX).expect("fixtures/index.json parses")
}

fn fixture(idx: &Value, name: &str) -> Value {
    idx["fixtures"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["name"] == Value::String(name.to_string()))
        .unwrap_or_else(|| panic!("fixture {name} not found"))
        .clone()
}

#[derive(Clone)]
struct NoSleep;
impl Sleeper for NoSleep {
    fn sleep(&self, _dur: Duration) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        Box::pin(async {})
    }
}

fn client(server: &MockServer) -> DeepL {
    DeepL::builder("k:fx")
        .server_url(server.uri())
        .sleeper(Arc::new(NoSleep))
        .build()
        .unwrap()
}

/// A unique temp path under the OS temp dir (the test name keeps it collision-free).
fn temp_path(name: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!("deepl-doc-test-{name}"))
}

#[tokio::test]
async fn document_round_trip_upload_poll_download() {
    let idx = fixtures();
    let server = MockServer::start().await;

    // Upload -> handle.
    let upload = fixture(&idx, "document_upload");
    Mock::given(method("POST"))
        .and(path("/v2/document"))
        .respond_with(ResponseTemplate::new(200).set_body_json(upload["response"]["body"].clone()))
        .mount(&server)
        .await;

    // Status sequence: queued -> translating -> done (each served once, in order).
    let seq = fixture(&idx, "document_status_sequence");
    let responses = seq["responses"].as_array().unwrap();
    for stage in &responses[..responses.len() - 1] {
        Mock::given(method("POST"))
            .and(path("/v2/document/doc-1234567890"))
            .respond_with(ResponseTemplate::new(200).set_body_json(stage["body"].clone()))
            .up_to_n_times(1)
            .mount(&server)
            .await;
    }
    let done = responses.last().unwrap();
    Mock::given(method("POST"))
        .and(path("/v2/document/doc-1234567890"))
        .and(body_json(seq["request"]["body"].clone()))
        .respond_with(ResponseTemplate::new(200).set_body_json(done["body"].clone()))
        .mount(&server)
        .await;

    // Result download -> streamed bytes.
    let result = fixture(&idx, "document_result");
    let expected = result["response"]["body_text"]
        .as_str()
        .unwrap()
        .to_string();
    Mock::given(method("POST"))
        .and(path("/v2/document/doc-1234567890/result"))
        .and(body_json(result["request"]["body"].clone()))
        .respond_with(ResponseTemplate::new(200).set_body_string(expected.clone()))
        .mount(&server)
        .await;

    let input = temp_path("input.txt");
    let output = temp_path("output.txt");
    std::fs::write(&input, b"Hello, world!").unwrap();

    let status = client(&server)
        .translate_document_from_path(&input, &output, "DE")
        .await
        .expect("document round trip should succeed");

    assert_eq!(status.status, DocStatus::Done);
    assert_eq!(status.billed_characters, Some(11));

    let written = std::fs::read_to_string(&output).unwrap();
    assert_eq!(written, expected);

    let _ = std::fs::remove_file(&input);
    let _ = std::fs::remove_file(&output);
}

#[tokio::test]
async fn document_error_carries_the_handle() {
    let idx = fixtures();
    let server = MockServer::start().await;

    let upload = fixture(&idx, "document_upload");
    Mock::given(method("POST"))
        .and(path("/v2/document"))
        .respond_with(ResponseTemplate::new(200).set_body_json(upload["response"]["body"].clone()))
        .mount(&server)
        .await;

    let err_fx = fixture(&idx, "document_status_error");
    Mock::given(method("POST"))
        .and(path("/v2/document/doc-1234567890"))
        .respond_with(ResponseTemplate::new(200).set_body_json(err_fx["response"]["body"].clone()))
        .mount(&server)
        .await;

    let input = temp_path("err-input.txt");
    let output = temp_path("err-output.txt");
    std::fs::write(&input, b"Hello").unwrap();

    let err = client(&server)
        .translate_document_from_path(&input, &output, "DE")
        .await
        .expect_err("an errored document must surface as an error");

    match &err {
        deepl::Error::Document { handle, message } => {
            assert_eq!(handle.document_id, "doc-1234567890");
            assert_eq!(handle.document_key, "key-abcdef0123456789");
            assert_eq!(message, "Unsupported file type");
        }
        other => panic!("expected Error::Document, got {other:?}"),
    }

    // The document_key is a bearer credential: Debug must redact it (even though
    // the handle is retained in the error for recovery).
    let debug = format!("{err:?}");
    assert!(
        !debug.contains("key-abcdef0123456789"),
        "document_key leaked: {debug}"
    );
    assert!(debug.contains("<redacted>"));
    assert!(
        debug.contains("doc-1234567890"),
        "document_id should stay visible"
    );

    // The output file must not have been created on failure.
    assert!(!output.exists());
    let _ = std::fs::remove_file(&input);
}

#[tokio::test]
async fn download_streams_a_large_body_to_disk() {
    // Guards the bounded-memory streaming contract: a >=1MB result must download
    // intact (the body is streamed chunk-by-chunk to the file, never buffered
    // whole). Mirrors the Haskell SDK's >=1MB fakeBodyReader test.
    let server = MockServer::start().await;
    let big = "a".repeat(1_500_000); // 1.5 MB
    Mock::given(method("POST"))
        .and(path("/v2/document/doc-1234567890/result"))
        .respond_with(ResponseTemplate::new(200).set_body_string(big.clone()))
        .mount(&server)
        .await;

    let handle = deepl::DocumentHandle {
        document_id: "doc-1234567890".to_string(),
        document_key: "key-abcdef0123456789".to_string(),
    };
    let output = temp_path("large-output.bin");
    client(&server)
        .download_document(&handle, &output)
        .await
        .expect("large download should stream to disk");

    let written = std::fs::metadata(&output).unwrap().len();
    assert_eq!(
        written,
        big.len() as u64,
        "the full 1.5MB body must be written"
    );
    let _ = std::fs::remove_file(&output);
}

#[tokio::test]
async fn upload_is_not_retried_on_429() {
    // Billing safety: a document is billed on acceptance, so a retried upload
    // could double-bill. A 429 on upload must surface immediately, with exactly
    // one request reaching the server (NOT routed through the retry core).
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v2/document"))
        .respond_with(ResponseTemplate::new(429))
        .mount(&server)
        .await;

    let err = client(&server)
        .upload_document(DocumentUpload {
            filename: "a.txt".to_string(),
            content: b"hello".to_vec(),
            target_lang: "DE".to_string(),
            source_lang: None,
            formality: None,
        })
        .await
        .expect_err("a 429 on upload must surface, not retry");
    assert!(matches!(err, deepl::Error::TooManyRequests));

    let requests = server.received_requests().await.unwrap();
    assert_eq!(
        requests.len(),
        1,
        "upload must be issued exactly once (billed on acceptance), got {}",
        requests.len()
    );
}

#[tokio::test]
async fn poll_times_out_after_300_seconds_of_waiting() {
    // A document stuck "translating" must abort once the accumulated poll wait
    // would exceed 300s — measured from the (no-op) injected sleeps, so the test
    // is deterministic and does not actually wait.
    let server = MockServer::start().await;
    let upload = fixture(&fixtures(), "document_upload");
    Mock::given(method("POST"))
        .and(path("/v2/document"))
        .respond_with(ResponseTemplate::new(200).set_body_json(upload["response"]["body"].clone()))
        .mount(&server)
        .await;
    // Status always "translating" (no seconds_remaining → 5s interval).
    Mock::given(method("POST"))
        .and(path("/v2/document/doc-1234567890"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            serde_json::json!({ "document_id": "doc-1234567890", "status": "translating" }),
        ))
        .mount(&server)
        .await;

    let input = temp_path("timeout-input.txt");
    let output = temp_path("timeout-output.txt");
    std::fs::write(&input, b"Hello").unwrap();

    let err = client(&server)
        .translate_document_from_path(&input, &output, "DE")
        .await
        .expect_err("a never-finishing document must time out");
    match err {
        deepl::Error::Document { message, .. } => {
            assert!(
                message.contains("300 seconds"),
                "unexpected message: {message}"
            );
        }
        other => panic!("expected Error::Document timeout, got {other:?}"),
    }
    let _ = std::fs::remove_file(&input);
}
