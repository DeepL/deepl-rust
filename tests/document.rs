//! Offline document-translation tests: upload, status, wait, download and the
//! `translate_document` composite against wiremock or a raw TCP server.

use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use deepl::{DeepLClient, DocumentHandle, DocumentStatusCode, Error, Formality, Sleeper};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use wiremock::matchers::{body_json, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const DOC_ID: &str = "04DE5AD98A02647D83285A36021911C6";
const DOC_KEY: &str = "0CB0054F1C132C1625B392EADDA41CB754A742822F6877173029A6C487E7F60A";

/// Records requested waits instead of waiting, unless `real` is set.
#[derive(Clone, Default)]
struct RecordingSleeper {
    delays: Arc<Mutex<Vec<Duration>>>,
    real: bool,
}

impl RecordingSleeper {
    fn real() -> Self {
        Self {
            real: true,
            ..Self::default()
        }
    }

    fn delays(&self) -> Vec<Duration> {
        self.delays.lock().unwrap().clone()
    }
}

impl Sleeper for RecordingSleeper {
    fn sleep(&self, dur: Duration) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        self.delays.lock().unwrap().push(dur);
        let real = self.real;
        Box::pin(async move {
            if real {
                tokio::time::sleep(dur).await;
            }
        })
    }
}

fn client_for(url: &str, sleeper: &RecordingSleeper) -> DeepLClient {
    DeepLClient::builder("k")
        .server_url(url)
        .sleeper(Arc::new(sleeper.clone()))
        .build()
        .unwrap()
}

fn handle() -> DocumentHandle {
    serde_json::from_value(json!({ "document_id": DOC_ID, "document_key": DOC_KEY })).unwrap()
}

/// A path under a fresh temp directory; the file itself does not exist.
fn temp_path(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "deepl-rust-doc-{}-{}",
        std::process::id(),
        fastrand::u64(..)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join(name)
}

/// An existing input file with `content`.
fn input_file(name: &str, content: &[u8]) -> PathBuf {
    let path = temp_path(name);
    std::fs::write(&path, content).unwrap();
    path
}

fn status_path() -> String {
    format!("/v2/document/{DOC_ID}")
}

fn result_path() -> String {
    format!("/v2/document/{DOC_ID}/result")
}

fn key_body() -> Value {
    json!({ "document_key": DOC_KEY })
}

async fn mount_upload(server: &MockServer) {
    Mock::given(method("POST"))
        .and(path("/v2/document"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({ "document_id": DOC_ID, "document_key": DOC_KEY })),
        )
        .mount(server)
        .await;
}

/// Answer the status requests with `statuses` in order, then the last one.
async fn mount_statuses(server: &MockServer, statuses: Vec<Value>) {
    let n = statuses.len();
    for (i, status) in statuses.into_iter().enumerate() {
        let mock = Mock::given(method("POST"))
            .and(path(status_path()))
            .and(body_json(key_body()))
            .respond_with(ResponseTemplate::new(200).set_body_json(status));
        let mock = if i + 1 < n {
            mock.up_to_n_times(1)
        } else {
            mock
        };
        mock.with_priority(u8::try_from(i + 1).unwrap())
            .mount(server)
            .await;
    }
}

async fn mount_result(server: &MockServer, body: &str) {
    Mock::given(method("POST"))
        .and(path(result_path()))
        .and(body_json(key_body()))
        .respond_with(ResponseTemplate::new(200).set_body_string(body))
        .mount(server)
        .await;
}

async fn requests(server: &MockServer) -> usize {
    server.received_requests().await.unwrap().len()
}

/// One multipart part: its name, file name and content.
#[derive(Debug, PartialEq)]
struct Part {
    name: String,
    filename: Option<String>,
    content: Vec<u8>,
}

/// The parts of the single upload request `server` received.
async fn upload_parts(server: &MockServer) -> Vec<Part> {
    let reqs = server.received_requests().await.unwrap();
    let uploads: Vec<_> = reqs
        .iter()
        .filter(|r| r.url.path() == "/v2/document")
        .collect();
    assert_eq!(uploads.len(), 1, "expected one upload request");
    let req = uploads[0];
    assert_eq!(req.method.as_str(), "POST");
    let content_type = req.headers.get("content-type").unwrap().to_str().unwrap();
    let boundary = content_type
        .split("boundary=")
        .nth(1)
        .expect("multipart boundary");
    parse_multipart(&req.body, boundary)
}

fn parse_multipart(body: &[u8], boundary: &str) -> Vec<Part> {
    let delimiter = format!("--{boundary}");
    let mut parts = Vec::new();
    let mut rest = body;
    while let Some(start) = find(rest, delimiter.as_bytes()) {
        rest = &rest[start + delimiter.len()..];
        if rest.starts_with(b"--") {
            break;
        }
        let headers_end = find(rest, b"\r\n\r\n").unwrap();
        let headers = String::from_utf8_lossy(&rest[..headers_end]).to_string();
        let body_start = headers_end + 4;
        let end = find(&rest[body_start..], delimiter.as_bytes()).unwrap();
        let content = rest[body_start..body_start + end - 2].to_vec();
        let attr = |key: &str| {
            let marker = format!("{key}=\"");
            headers.find(&marker).map(|i| {
                let value = &headers[i + marker.len()..];
                value[..value.find('"').unwrap()].to_string()
            })
        };
        parts.push(Part {
            name: attr("name").unwrap(),
            filename: attr("filename"),
            content,
        });
        rest = &rest[body_start + end..];
    }
    parts
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// The text fields of `parts`, sorted, and the file part.
fn fields_and_file(mut parts: Vec<Part>) -> (Vec<(String, String)>, Part) {
    let file_idx = parts
        .iter()
        .position(|p| p.name == "file")
        .expect("file part");
    let file = parts.remove(file_idx);
    let mut fields: Vec<_> = parts
        .into_iter()
        .map(|p| (p.name, String::from_utf8(p.content).unwrap()))
        .collect();
    fields.sort();
    (fields, file)
}

fn pairs(fields: &[(&str, &str)]) -> Vec<(String, String)> {
    let mut v: Vec<_> = fields
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    v.sort();
    v
}

#[tokio::test]
async fn translate_document_uploads_waits_and_downloads() {
    let server = MockServer::start().await;
    mount_upload(&server).await;
    mount_statuses(
        &server,
        vec![
            json!({ "document_id": DOC_ID, "status": "queued" }),
            json!({ "document_id": DOC_ID, "status": "translating", "seconds_remaining": 60 }),
            json!({ "document_id": DOC_ID, "status": "done", "billed_characters": 42 }),
        ],
    )
    .await;
    mount_result(&server, "Hallo, Welt!").await;
    let rec = RecordingSleeper::default();
    let input = input_file("input.txt", b"Hello, world!");
    let output = temp_path("output.txt");

    let status = client_for(&server.uri(), &rec)
        .translate_document(&input, &output, "DE")
        .send()
        .await
        .unwrap();

    assert_eq!(status.document_id, DOC_ID);
    assert_eq!(status.status, DocumentStatusCode::Done);
    assert_eq!(status.billed_characters, Some(42));
    assert!(status.ok() && status.done());
    assert_eq!(std::fs::read_to_string(&output).unwrap(), "Hallo, Welt!");
    // Every 5 s, whatever `seconds_remaining` says.
    assert_eq!(rec.delays(), vec![Duration::from_secs(5); 2]);
    let (fields, file) = fields_and_file(upload_parts(&server).await);
    assert_eq!(fields, pairs(&[("target_lang", "DE")]));
    assert_eq!(file.filename.as_deref(), Some("input.txt"));
    assert_eq!(file.content, b"Hello, world!");
}

#[tokio::test]
async fn upload_sends_every_option() {
    let server = MockServer::start().await;
    mount_upload(&server).await;
    let rec = RecordingSleeper::default();
    let input = input_file("input.txt", b"content");

    let handle = client_for(&server.uri(), &rec)
        .translate_document_upload(&input, "DE")
        .source_lang("EN")
        .formality(Formality::PreferLess)
        .glossary_ids(["g1", "g2"])
        .style_rule("s1")
        .style_profile("p1")
        .translation_memory("tm1")
        .translation_memory_threshold(80)
        .filename("report.docx")
        .output_format("pdf")
        .enable_watermark(true)
        .send()
        .await
        .unwrap();

    assert_eq!(handle.document_id, DOC_ID);
    assert_eq!(handle.document_key, DOC_KEY);
    let (fields, file) = fields_and_file(upload_parts(&server).await);
    assert_eq!(
        fields,
        pairs(&[
            ("target_lang", "DE"),
            ("source_lang", "EN"),
            ("formality", "prefer_less"),
            ("glossary_ids", "g1,g2"),
            ("style_id", "s1"),
            ("style_profile_id", "p1"),
            ("translation_memory_id", "tm1"),
            ("translation_memory_threshold", "80"),
            ("output_format", "pdf"),
            ("enable_watermark", "true"),
        ])
    );
    assert_eq!(file.filename.as_deref(), Some("report.docx"));
    assert_eq!(file.content, b"content");
}

#[tokio::test]
async fn upload_sends_glossary_and_watermark_false() {
    let server = MockServer::start().await;
    mount_upload(&server).await;
    let rec = RecordingSleeper::default();
    let input = input_file("input.txt", b"content");

    client_for(&server.uri(), &rec)
        .translate_document_upload(&input, "DE")
        .source_lang("EN")
        .glossary("g1")
        .enable_watermark(false)
        .send()
        .await
        .unwrap();

    let (fields, _) = fields_and_file(upload_parts(&server).await);
    assert_eq!(
        fields,
        pairs(&[
            ("target_lang", "DE"),
            ("source_lang", "EN"),
            ("glossary_id", "g1"),
            ("enable_watermark", "false"),
        ])
    );
}

#[tokio::test]
async fn upload_extra_body_parameters_replace_remove_and_add_fields() {
    let server = MockServer::start().await;
    mount_upload(&server).await;
    let rec = RecordingSleeper::default();
    let input = input_file("input.txt", b"content");

    client_for(&server.uri(), &rec)
        .translate_document_upload(&input, "DE")
        .source_lang("EN")
        .formality("more")
        .extra_body_parameters([
            ("formality", json!("less")),
            ("source_lang", Value::Null),
            ("enable_beta_languages", json!(true)),
            ("custom_instructions", json!(["a", "b"])),
        ])
        .send()
        .await
        .unwrap();

    let (fields, _) = fields_and_file(upload_parts(&server).await);
    assert_eq!(
        fields,
        pairs(&[
            ("target_lang", "DE"),
            ("formality", "less"),
            ("enable_beta_languages", "true"),
            ("custom_instructions", "a,b"),
        ])
    );
}

#[tokio::test]
async fn upload_argument_errors_send_no_request() {
    let server = MockServer::start().await;
    mount_upload(&server).await;
    let rec = RecordingSleeper::default();
    let client = client_for(&server.uri(), &rec);
    let input = input_file("input.txt", b"content");
    let missing = temp_path("missing.txt");

    let cases = [
        (
            "missing input",
            client.translate_document_upload(&missing, "DE"),
        ),
        (
            "empty target_lang",
            client.translate_document_upload(&input, ""),
        ),
        (
            "empty source_lang",
            client
                .translate_document_upload(&input, "DE")
                .source_lang(""),
        ),
        (
            "glossary and glossary_ids",
            client
                .translate_document_upload(&input, "DE")
                .source_lang("EN")
                .glossary("g1")
                .glossary_ids(["g2"]),
        ),
        (
            "six glossary_ids",
            client
                .translate_document_upload(&input, "DE")
                .source_lang("EN")
                .glossary_ids(["1", "2", "3", "4", "5", "6"]),
        ),
        (
            "glossary without source_lang",
            client
                .translate_document_upload(&input, "DE")
                .glossary("g1"),
        ),
        (
            "glossary_ids without source_lang",
            client
                .translate_document_upload(&input, "DE")
                .glossary_ids(["g1"]),
        ),
        (
            "threshold without translation_memory",
            client
                .translate_document_upload(&input, "DE")
                .translation_memory_threshold(50),
        ),
        (
            "threshold above 100",
            client
                .translate_document_upload(&input, "DE")
                .translation_memory("tm1")
                .translation_memory_threshold(101),
        ),
    ];
    for (case, upload) in cases {
        let err = upload.send().await.unwrap_err();
        assert!(matches!(err, Error::Argument { .. }), "{case}: {err:?}");
    }
    assert_eq!(requests(&server).await, 0);
}

const TM_OBJECT_ID: &str = "a74d88fb-ed2a-4943-a664-a4512398b994";
const INSTRUCTIONS: [&str; 2] = ["Use a friendly, \"diplomatic\" tone – bitte", "Be brief"];

fn tm_info() -> deepl::TranslationMemoryInfo {
    serde_json::from_value(json!({
        "translation_memory_id": TM_OBJECT_ID, "name": "m",
        "source_language": "en", "target_languages": ["de"], "segment_count": 1
    }))
    .unwrap()
}

/// Asserts that `parts` holds each of the two new fields once, with the IDs
/// `tm1` and [`TM_OBJECT_ID`] and the decoded [`INSTRUCTIONS`].
fn assert_tm_ids_and_instructions(parts: &[Part]) {
    let values = |name: &str| -> Vec<String> {
        parts
            .iter()
            .filter(|p| p.name == name)
            .map(|p| String::from_utf8(p.content.clone()).unwrap())
            .collect()
    };
    assert_eq!(
        values("translation_memory_ids"),
        vec![format!("tm1,{TM_OBJECT_ID}")]
    );
    let instructions = values("custom_instructions");
    assert_eq!(instructions.len(), 1, "{instructions:?}");
    let decoded: Vec<String> = serde_json::from_str(&instructions[0]).unwrap();
    assert_eq!(decoded, INSTRUCTIONS);
}

#[tokio::test]
async fn upload_sends_translation_memory_ids_and_custom_instructions() {
    let server = MockServer::start().await;
    mount_upload(&server).await;
    let input = input_file("input.txt", b"content");

    client_for(&server.uri(), &RecordingSleeper::default())
        .translate_document_upload(&input, "DE")
        .translation_memory_ids([
            deepl::TranslationMemoryRef::from("tm1"),
            (&tm_info()).into(),
        ])
        .custom_instructions(INSTRUCTIONS)
        .send()
        .await
        .unwrap();

    assert_tm_ids_and_instructions(&upload_parts(&server).await);
}

#[tokio::test]
async fn translate_document_sends_translation_memory_ids_and_custom_instructions() {
    let server = MockServer::start().await;
    mount_upload(&server).await;
    mount_statuses(
        &server,
        vec![json!({ "document_id": DOC_ID, "status": "done" })],
    )
    .await;
    mount_result(&server, "Hallo").await;
    let input = input_file("input.txt", b"Hello");
    let output = temp_path("output.txt");

    client_for(&server.uri(), &RecordingSleeper::default())
        .translate_document(&input, &output, "DE")
        .translation_memory_ids([
            deepl::TranslationMemoryRef::from("tm1"),
            (&tm_info()).into(),
        ])
        .custom_instructions(INSTRUCTIONS.map(String::from))
        .send()
        .await
        .unwrap();

    assert_tm_ids_and_instructions(&upload_parts(&server).await);
}

#[tokio::test]
async fn upload_sends_threshold_with_only_translation_memory_ids() {
    let server = MockServer::start().await;
    mount_upload(&server).await;
    let input = input_file("input.txt", b"content");

    client_for(&server.uri(), &RecordingSleeper::default())
        .translate_document_upload(&input, "DE")
        .translation_memory_ids(["tm1", "tm2"])
        .translation_memory_threshold(90)
        .send()
        .await
        .unwrap();

    let (fields, _) = fields_and_file(upload_parts(&server).await);
    assert_eq!(
        fields,
        pairs(&[
            ("target_lang", "DE"),
            ("translation_memory_ids", "tm1,tm2"),
            ("translation_memory_threshold", "90"),
        ])
    );
}

#[tokio::test]
async fn upload_omits_empty_translation_memory_ids_and_custom_instructions() {
    let server = MockServer::start().await;
    mount_upload(&server).await;
    let input = input_file("input.txt", b"content");

    client_for(&server.uri(), &RecordingSleeper::default())
        .translate_document_upload(&input, "DE")
        .translation_memory_ids(Vec::<String>::new())
        .custom_instructions(Vec::<String>::new())
        .send()
        .await
        .unwrap();

    let (fields, _) = fields_and_file(upload_parts(&server).await);
    assert_eq!(fields, pairs(&[("target_lang", "DE")]));
}

#[tokio::test]
async fn upload_rejects_threshold_with_empty_translation_memory_ids() {
    let server = MockServer::start().await;
    mount_upload(&server).await;
    let input = input_file("input.txt", b"content");

    let err = client_for(&server.uri(), &RecordingSleeper::default())
        .translate_document_upload(&input, "DE")
        .translation_memory_ids(Vec::<String>::new())
        .translation_memory_threshold(90)
        .send()
        .await
        .unwrap_err();

    assert!(matches!(err, Error::Argument { .. }), "{err:?}");
    assert_eq!(requests(&server).await, 0);
}

#[tokio::test]
async fn upload_of_an_unreadable_input_is_an_io_error() {
    let server = MockServer::start().await;
    mount_upload(&server).await;
    let rec = RecordingSleeper::default();
    let dir = temp_path("a-directory");
    std::fs::create_dir(&dir).unwrap();

    let err = client_for(&server.uri(), &rec)
        .translate_document_upload(&dir, "DE")
        .send()
        .await
        .unwrap_err();

    assert!(matches!(err, Error::Io { .. }), "{err:?}");
    assert_eq!(requests(&server).await, 0);
}

#[tokio::test]
async fn upload_is_retried_on_429_but_not_on_5xx() {
    for (status, expected) in [(429u16, 2usize), (500, 1)] {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v2/document"))
            .respond_with(ResponseTemplate::new(status))
            .mount(&server)
            .await;
        let rec = RecordingSleeper::default();
        let client = DeepLClient::builder("k")
            .server_url(server.uri())
            .sleeper(Arc::new(rec))
            .max_retries(1)
            .build()
            .unwrap();
        let input = input_file("input.txt", b"content");
        let _ = client
            .translate_document_upload(&input, "DE")
            .send()
            .await
            .unwrap_err();
        assert_eq!(requests(&server).await, expected, "HTTP {status}");
    }
}

#[tokio::test]
async fn get_status_parses_every_field_and_leaves_absent_ones_unset() {
    let server = MockServer::start().await;
    mount_statuses(
        &server,
        vec![
            json!({
                "document_id": DOC_ID,
                "status": "translating",
                "seconds_remaining": 20,
                "billed_characters": 1000,
                "error_message": "none"
            }),
            json!({ "document_id": DOC_ID, "status": "queued" }),
        ],
    )
    .await;
    let client = client_for(&server.uri(), &RecordingSleeper::default());

    let full = client
        .translate_document_get_status(&handle())
        .await
        .unwrap();
    assert_eq!(full.document_id, DOC_ID);
    assert_eq!(full.status, DocumentStatusCode::Translating);
    assert_eq!(full.seconds_remaining, Some(20));
    assert_eq!(full.billed_characters, Some(1000));
    assert_eq!(full.error_message.as_deref(), Some("none"));

    let bare = client
        .translate_document_get_status(&handle())
        .await
        .unwrap();
    assert_eq!(bare.status, DocumentStatusCode::Queued);
    assert_eq!(bare.seconds_remaining, None);
    assert_eq!(bare.billed_characters, None);
    assert_eq!(bare.error_message, None);
}

#[tokio::test]
async fn status_ok_and_done() {
    for (status, ok, done) in [
        ("queued", true, false),
        ("translating", true, false),
        ("done", true, true),
        ("error", false, false),
        ("archived", true, false),
    ] {
        let s: deepl::DocumentStatus =
            serde_json::from_value(json!({ "document_id": DOC_ID, "status": status })).unwrap();
        assert_eq!((s.ok(), s.done()), (ok, done), "{status}");
    }
}

#[tokio::test]
async fn wait_polls_every_5_seconds_through_unknown_statuses() {
    let server = MockServer::start().await;
    mount_statuses(
        &server,
        vec![
            json!({ "document_id": DOC_ID, "status": "queued" }),
            json!({ "document_id": DOC_ID, "status": "archiving" }),
            json!({ "document_id": DOC_ID, "status": "translating", "seconds_remaining": 1 }),
            json!({ "document_id": DOC_ID, "status": "done", "billed_characters": 7 }),
        ],
    )
    .await;
    let rec = RecordingSleeper::default();

    let status = client_for(&server.uri(), &rec)
        .translate_document_wait_until_done(&handle())
        .send()
        .await
        .unwrap();

    assert!(status.done());
    assert_eq!(status.billed_characters, Some(7));
    assert_eq!(requests(&server).await, 4);
    assert_eq!(rec.delays(), vec![Duration::from_secs(5); 3]);
}

#[tokio::test]
async fn wait_returns_the_api_error_message_on_failure() {
    let server = MockServer::start().await;
    mount_statuses(
        &server,
        vec![
            json!({ "document_id": DOC_ID, "status": "translating" }),
            json!({ "document_id": DOC_ID, "status": "error", "error_message": "Unsupported file" }),
        ],
    )
    .await;

    let err = client_for(&server.uri(), &RecordingSleeper::default())
        .translate_document_wait_until_done(&handle())
        .send()
        .await
        .unwrap_err();

    assert!(
        matches!(&err, Error::Api { status: None, message, should_retry: false, .. }
            if message == "Unsupported file"),
        "{err:?}"
    );
}

#[tokio::test]
async fn wait_with_zero_timeout_checks_the_status_once() {
    let server = MockServer::start().await;
    mount_statuses(
        &server,
        vec![json!({ "document_id": DOC_ID, "status": "queued" })],
    )
    .await;
    let rec = RecordingSleeper::default();

    let err = client_for(&server.uri(), &rec)
        .translate_document_wait_until_done(&handle())
        .timeout(Duration::ZERO)
        .send()
        .await
        .unwrap_err();

    assert!(matches!(err, Error::Api { status: None, .. }), "{err:?}");
    assert_eq!(requests(&server).await, 1);
    assert!(rec.delays().is_empty());
}

#[tokio::test]
async fn wait_with_the_largest_timeout_returns_a_done_document() {
    let server = MockServer::start().await;
    mount_statuses(
        &server,
        vec![json!({ "document_id": DOC_ID, "status": "done", "billed_characters": 42 })],
    )
    .await;

    let status = client_for(&server.uri(), &RecordingSleeper::default())
        .translate_document_wait_until_done(&handle())
        .timeout(Duration::MAX)
        .send()
        .await
        .unwrap();

    assert!(status.done());
}

#[tokio::test]
async fn wait_cuts_the_last_sleep_to_the_timeout() {
    let server = MockServer::start().await;
    mount_statuses(
        &server,
        vec![json!({ "document_id": DOC_ID, "status": "translating" })],
    )
    .await;
    let rec = RecordingSleeper::real();
    let timeout = Duration::from_millis(300);

    let started = Instant::now();
    let err = client_for(&server.uri(), &rec)
        .translate_document_wait_until_done(&handle())
        .timeout(timeout)
        .send()
        .await
        .unwrap_err();

    assert!(matches!(err, Error::Api { status: None, .. }), "{err:?}");
    assert!(started.elapsed() < Duration::from_secs(2));
    assert_eq!(requests(&server).await, 2);
    let delays = rec.delays();
    assert_eq!(delays.len(), 1);
    assert!(delays[0] <= timeout, "{delays:?}");
}

#[tokio::test]
async fn download_writes_the_result_and_sends_the_key() {
    let server = MockServer::start().await;
    mount_result(&server, "translated").await;
    let output = temp_path("out.txt");

    client_for(&server.uri(), &RecordingSleeper::default())
        .translate_document_download(&handle(), &output)
        .await
        .unwrap();

    assert_eq!(std::fs::read_to_string(&output).unwrap(), "translated");
}

#[tokio::test]
async fn download_streams_a_large_body_to_disk() {
    let server = MockServer::start().await;
    let big = "x".repeat(1024 * 1024);
    mount_result(&server, &big).await;
    let output = temp_path("big.bin");

    client_for(&server.uri(), &RecordingSleeper::default())
        .translate_document_download(&handle(), &output)
        .await
        .unwrap();

    assert_eq!(std::fs::metadata(&output).unwrap().len(), big.len() as u64);
}

#[tokio::test]
async fn download_503_is_retried_then_document_not_ready() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(result_path()))
        .respond_with(
            ResponseTemplate::new(503).set_body_json(json!({ "message": "Document not ready" })),
        )
        .mount(&server)
        .await;
    let output = temp_path("out.txt");
    let client = DeepLClient::builder("k")
        .server_url(server.uri())
        .sleeper(Arc::new(RecordingSleeper::default()))
        .max_retries(1)
        .build()
        .unwrap();

    let err = client
        .translate_document_download(&handle(), &output)
        .await
        .unwrap_err();

    assert!(
        matches!(&err, Error::DocumentNotReady { message, .. } if message == "Document not ready"),
        "{err:?}"
    );
    assert_eq!(err.status(), Some(503));
    assert!(err.should_retry());
    assert_eq!(requests(&server).await, 2);
    assert!(!output.exists(), "a failed download leaves no file");
}

#[tokio::test]
async fn download_to_an_existing_file_sends_no_request() {
    let server = MockServer::start().await;
    mount_result(&server, "translated").await;
    let output = input_file("exists.txt", b"keep me");

    let err = client_for(&server.uri(), &RecordingSleeper::default())
        .translate_document_download(&handle(), &output)
        .await
        .unwrap_err();

    assert!(matches!(err, Error::Io { .. }), "{err:?}");
    assert_eq!(requests(&server).await, 0);
    assert_eq!(std::fs::read(&output).unwrap(), b"keep me");
}

#[tokio::test]
async fn an_empty_document_id_sends_no_request() {
    let server = MockServer::start().await;
    let client = client_for(&server.uri(), &RecordingSleeper::default());
    let handle = DocumentHandle::new("", DOC_KEY);
    let output = std::env::temp_dir().join(format!("deepl-empty-id-{}.txt", std::process::id()));

    let err = client
        .translate_document_get_status(&handle)
        .await
        .unwrap_err();
    assert!(matches!(err, Error::Argument { .. }), "{err:?}");
    let err = client
        .translate_document_download(&handle, &output)
        .await
        .unwrap_err();
    assert!(matches!(err, Error::Argument { .. }), "{err:?}");

    assert_eq!(requests(&server).await, 0);
    assert!(!output.exists(), "no output file is created");
}

/// A raw HTTP server that answers the first connection with `first` and every
/// later one with `rest`, closing each connection after the answer.
async fn sequence_server(first: &'static [u8], rest: &'static [u8]) -> (String, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let count = Arc::new(AtomicUsize::new(0));
    let counter = count.clone();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let n = counter.fetch_add(1, Ordering::SeqCst);
            tokio::spawn(async move {
                read_request(&mut socket).await;
                let _ = socket.write_all(if n == 0 { first } else { rest }).await;
                let _ = socket.shutdown().await;
            });
        }
    });
    (format!("http://{addr}"), count)
}

/// Read one HTTP request with a `Content-Length` body; returns its path.
async fn read_request(socket: &mut tokio::net::TcpStream) -> String {
    read_request_at(socket, None).await
}

/// Like [`read_request`], reading at most `bytes` every `pause`, if given.
async fn read_request_at(
    socket: &mut tokio::net::TcpStream,
    rate: Option<(usize, Duration)>,
) -> String {
    let mut buf = Vec::new();
    let mut tmp = vec![0u8; rate.map_or(64 * 1024, |r| r.0)];
    let path = |buf: &[u8]| {
        let line = String::from_utf8_lossy(buf);
        line.split(' ').nth(1).unwrap_or_default().to_string()
    };
    loop {
        let n = socket.read(&mut tmp).await.unwrap_or(0);
        if n == 0 {
            return path(&buf);
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(end) = find(&buf, b"\r\n\r\n") {
            let headers = String::from_utf8_lossy(&buf[..end]).to_ascii_lowercase();
            let length: usize = headers
                .lines()
                .find_map(|l| l.strip_prefix("content-length:"))
                .map_or(0, |v| v.trim().parse().unwrap());
            if buf.len() >= end + 4 + length {
                return path(&buf);
            }
        }
        if let Some((_, pause)) = rate {
            tokio::time::sleep(pause).await;
        }
    }
}

#[tokio::test]
async fn a_cut_off_download_is_retried_from_the_start() {
    let (url, count) = sequence_server(
        b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\npartial-",
        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
    )
    .await;
    let output = temp_path("out.txt");

    client_for(&url, &RecordingSleeper::default())
        .translate_document_download(&handle(), &output)
        .await
        .unwrap();

    assert_eq!(count.load(Ordering::SeqCst), 2);
    // Shorter than the cut-off first body, so nothing of it may remain.
    assert_eq!(std::fs::read_to_string(&output).unwrap(), "ok");
}

#[tokio::test]
async fn translate_document_failure_carries_the_handle_and_removes_the_output() {
    let server = MockServer::start().await;
    mount_upload(&server).await;
    mount_statuses(
        &server,
        vec![json!({ "document_id": DOC_ID, "status": "error", "error_message": "Unsupported file" })],
    )
    .await;
    let input = input_file("input.txt", b"Hello");
    let output = temp_path("out.txt");

    let err = client_for(&server.uri(), &RecordingSleeper::default())
        .translate_document(&input, &output, "DE")
        .send()
        .await
        .unwrap_err();

    let Error::DocumentTranslation { handle, source, .. } = &err else {
        panic!("expected DocumentTranslation, got {err:?}")
    };
    let handle = handle.as_ref().expect("handle set after upload");
    assert_eq!(handle.document_id, DOC_ID);
    assert_eq!(handle.document_key, DOC_KEY);
    assert_eq!(err.to_string(), "document translation failed");
    let chained = std::error::Error::source(&err).expect("the cause is the source");
    assert!(
        chained.to_string().contains("Unsupported file"),
        "{chained}"
    );
    assert!(
        matches!(source.as_ref(), Error::Api { message, .. } if message == "Unsupported file"),
        "{source:?}"
    );
    assert!(!output.exists());
}

#[tokio::test]
async fn translate_document_passes_the_timeout_to_the_wait() {
    let server = MockServer::start().await;
    mount_upload(&server).await;
    mount_statuses(
        &server,
        vec![json!({ "document_id": DOC_ID, "status": "queued" })],
    )
    .await;
    let rec = RecordingSleeper::default();
    let input = input_file("input.txt", b"Hello");

    let err = client_for(&server.uri(), &rec)
        .translate_document(&input, temp_path("out.txt"), "DE")
        .timeout(Duration::ZERO)
        .send()
        .await
        .unwrap_err();

    assert!(
        matches!(&err, Error::DocumentTranslation { handle: Some(_), source, .. }
            if matches!(source.as_ref(), Error::Api { status: None, .. })),
        "{err:?}"
    );
    assert!(rec.delays().is_empty());
}

#[tokio::test]
async fn translate_document_copies_status_and_retry_from_the_cause() {
    let server = MockServer::start().await;
    mount_upload(&server).await;
    mount_statuses(
        &server,
        vec![json!({ "document_id": DOC_ID, "status": "done" })],
    )
    .await;
    Mock::given(method("POST"))
        .and(path(result_path()))
        .respond_with(ResponseTemplate::new(503))
        .mount(&server)
        .await;
    let input = input_file("input.txt", b"Hello");
    let client = DeepLClient::builder("k")
        .server_url(server.uri())
        .sleeper(Arc::new(RecordingSleeper::default()))
        .max_retries(0)
        .build()
        .unwrap();

    let err = client
        .translate_document(&input, temp_path("out.txt"), "DE")
        .send()
        .await
        .unwrap_err();

    assert!(
        matches!(&err, Error::DocumentTranslation { handle: Some(_), source, .. }
            if matches!(source.as_ref(), Error::DocumentNotReady { .. })),
        "{err:?}"
    );
    assert_eq!(err.status(), Some(503));
    assert!(err.should_retry());
}

#[tokio::test]
async fn translate_document_with_a_missing_input_is_an_unwrapped_argument_error() {
    let server = MockServer::start().await;
    mount_upload(&server).await;
    let output = temp_path("out.txt");

    let err = client_for(&server.uri(), &RecordingSleeper::default())
        .translate_document(temp_path("missing.txt"), &output, "DE")
        .send()
        .await
        .unwrap_err();

    assert!(matches!(err, Error::Argument { .. }), "{err:?}");
    assert_eq!(requests(&server).await, 0);
    assert!(!output.exists());
}

#[tokio::test]
async fn translate_document_to_an_existing_output_fails_before_any_request() {
    let server = MockServer::start().await;
    mount_upload(&server).await;
    let input = input_file("input.txt", b"Hello");
    let output = input_file("exists.txt", b"keep me");

    let err = client_for(&server.uri(), &RecordingSleeper::default())
        .translate_document(&input, &output, "DE")
        .send()
        .await
        .unwrap_err();

    assert!(
        matches!(&err, Error::DocumentTranslation { handle: None, source, .. }
            if matches!(source.as_ref(), Error::Io { .. })),
        "{err:?}"
    );
    assert_eq!(requests(&server).await, 0);
    assert_eq!(std::fs::read(&output).unwrap(), b"keep me");
}

#[tokio::test]
async fn translate_document_wraps_upload_argument_errors() {
    let server = MockServer::start().await;
    mount_upload(&server).await;
    let input = input_file("input.txt", b"Hello");
    let output = temp_path("out.txt");

    let err = client_for(&server.uri(), &RecordingSleeper::default())
        .translate_document(&input, &output, "DE")
        .glossary("g1")
        .send()
        .await
        .unwrap_err();

    assert!(
        matches!(&err, Error::DocumentTranslation { handle: None, source, .. }
            if matches!(source.as_ref(), Error::Argument { .. })),
        "{err:?}"
    );
    assert_eq!(requests(&server).await, 0);
    assert!(!output.exists());
}

/// One step of a [`scripted_server`] answer.
enum Step {
    Write(Vec<u8>),
    Pause(Duration),
}

fn ok_head(content_length: usize) -> Step {
    Step::Write(
        format!("HTTP/1.1 200 OK\r\nContent-Length: {content_length}\r\nConnection: close\r\n\r\n")
            .into_bytes(),
    )
}

fn json_answer(body: Value) -> Vec<Step> {
    let body = body.to_string();
    vec![ok_head(body.len()), Step::Write(body.into_bytes())]
}

/// A raw HTTP server answering each request, one per connection, with the
/// steps `script` returns for its path. Records the request paths.
async fn scripted_server(
    script: impl Fn(&str) -> Vec<Step> + Send + Sync + 'static,
) -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let paths = Arc::new(Mutex::new(Vec::new()));
    let seen = paths.clone();
    let script = Arc::new(script);
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let script = script.clone();
            let seen = seen.clone();
            tokio::spawn(async move {
                let path = read_request(&mut socket).await;
                seen.lock().unwrap().push(path.clone());
                for step in script(&path) {
                    match step {
                        Step::Write(bytes) => {
                            if socket.write_all(&bytes).await.is_err() {
                                return;
                            }
                        }
                        Step::Pause(d) => tokio::time::sleep(d).await,
                    }
                }
                let _ = socket.shutdown().await;
            });
        }
    });
    (format!("http://{addr}"), paths)
}

/// Answers the upload and the status (done) requests, and the result request
/// with `result`.
fn document_script(result: fn() -> Vec<Step>) -> impl Fn(&str) -> Vec<Step> + Send + Sync {
    move |path| {
        if path == "/v2/document" {
            json_answer(json!({ "document_id": DOC_ID, "document_key": DOC_KEY }))
        } else if path.ends_with("/result") {
            result()
        } else {
            json_answer(json!({ "document_id": DOC_ID, "status": "done" }))
        }
    }
}

/// A result body that sends 10 of its 100 bytes, then stalls.
fn stalled_result() -> Vec<Step> {
    vec![
        ok_head(100),
        Step::Write(b"0123456789".to_vec()),
        Step::Pause(Duration::from_secs(60)),
    ]
}

fn timeout_client(url: &str, timeout: Duration) -> DeepLClient {
    DeepLClient::builder("k")
        .server_url(url)
        .sleeper(Arc::new(RecordingSleeper::default()))
        .timeout(timeout)
        .max_retries(0)
        .build()
        .unwrap()
}

#[tokio::test]
async fn a_download_that_keeps_moving_outlasts_the_timeout() {
    let (url, _) = scripted_server(|_| {
        let mut steps = vec![ok_head(10)];
        for i in 0..10u8 {
            steps.push(Step::Pause(Duration::from_millis(150)));
            steps.push(Step::Write(vec![b'0' + i]));
        }
        steps
    })
    .await;
    let output = temp_path("out.txt");

    let started = Instant::now();
    timeout_client(&url, Duration::from_millis(500))
        .translate_document_download(&handle(), &output)
        .await
        .unwrap();

    assert!(started.elapsed() > Duration::from_millis(1000));
    assert_eq!(std::fs::read_to_string(&output).unwrap(), "0123456789");
}

#[tokio::test]
async fn a_download_that_stalls_mid_body_times_out() {
    let (url, _) = scripted_server(|_| stalled_result()).await;
    let output = temp_path("out.txt");

    let started = Instant::now();
    let err = timeout_client(&url, Duration::from_millis(500))
        .translate_document_download(&handle(), &output)
        .await
        .unwrap_err();

    assert!(matches!(err, Error::Connection { .. }), "{err:?}");
    assert!(started.elapsed() < Duration::from_secs(3));
    assert!(!output.exists());
}

/// A server for one upload that reads it at about `rate` bytes per second, or
/// stops reading after `stop_after` bytes, then answers with a handle. Its
/// small receive buffer makes the client's sending follow the reading.
async fn slow_upload_server(rate: usize, stop_after: Option<usize>) -> String {
    let socket = tokio::net::TcpSocket::new_v4().unwrap();
    socket.set_recv_buffer_size(16 * 1024).unwrap();
    socket.bind("127.0.0.1:0".parse().unwrap()).unwrap();
    let listener = socket.listen(8).unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let chunk = 4096;
        let pause = Duration::from_secs_f64(chunk as f64 / rate as f64);
        if let Some(limit) = stop_after {
            let mut buf = vec![0u8; limit];
            let _ = socket.read_exact(&mut buf).await;
            tokio::time::sleep(Duration::from_secs(60)).await;
            return;
        }
        read_request_at(&mut socket, Some((chunk, pause))).await;
        for step in json_answer(json!({ "document_id": DOC_ID, "document_key": DOC_KEY })) {
            if let Step::Write(bytes) = step {
                let _ = socket.write_all(&bytes).await;
            }
        }
        let _ = socket.shutdown().await;
    });
    url
}

#[tokio::test(flavor = "multi_thread")]
async fn a_slow_upload_is_not_cut_by_the_attempt_timeout() {
    // 256 KiB at 64 KiB/s: about 4 s, four times the timeout.
    let url = slow_upload_server(64 * 1024, None).await;
    let input = input_file("big.bin", &vec![b'x'; 256 * 1024]);

    let started = Instant::now();
    let handle = timeout_client(&url, Duration::from_secs(1))
        .translate_document_upload(&input, "DE")
        .send()
        .await
        .unwrap();

    assert_eq!(handle.document_id, DOC_ID);
    assert!(started.elapsed() > Duration::from_secs(2));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_upload_the_server_stops_reading_times_out() {
    let url = slow_upload_server(64 * 1024, Some(16 * 1024)).await;
    let input = input_file("big.bin", &vec![b'x'; 64 * 1024]);

    let started = Instant::now();
    let err = timeout_client(&url, Duration::from_secs(1))
        .translate_document_upload(&input, "DE")
        .send()
        .await
        .unwrap_err();

    // The timeout plus 64 KiB at the 16 KiB/s the buffers are given to drain.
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
    let elapsed = started.elapsed();
    assert!(
        elapsed > Duration::from_secs(4) && elapsed < Duration::from_secs(8),
        "{elapsed:?}"
    );
}

#[tokio::test]
async fn a_dropped_download_removes_the_output() {
    let (url, _) = scripted_server(|_| stalled_result()).await;
    let output = temp_path("out.txt");
    let client = client_for(&url, &RecordingSleeper::default());

    let dropped = tokio::time::timeout(
        Duration::from_millis(500),
        client.translate_document_download(&handle(), &output),
    )
    .await;

    assert!(dropped.is_err(), "the download should still be running");
    assert!(!output.exists());
}

#[tokio::test]
async fn a_dropped_translate_document_removes_the_output() {
    let (url, paths) = scripted_server(document_script(stalled_result)).await;
    let input = input_file("input.txt", b"Hello");
    let output = temp_path("out.txt");
    let client = client_for(&url, &RecordingSleeper::default());

    let dropped = tokio::time::timeout(
        Duration::from_millis(500),
        client.translate_document(&input, &output, "DE").send(),
    )
    .await;

    assert!(dropped.is_err(), "the translation should still be running");
    assert!(paths.lock().unwrap().iter().any(|p| p.ends_with("/result")));
    assert!(!output.exists());
}

#[tokio::test]
async fn document_ids_are_percent_encoded_in_paths() {
    let (url, paths) = scripted_server(|path| {
        if path.ends_with("/result") {
            vec![ok_head(2), Step::Write(b"ok".to_vec())]
        } else {
            json_answer(json!({ "document_id": "a/b? c", "status": "done" }))
        }
    })
    .await;
    let handle: DocumentHandle =
        serde_json::from_value(json!({ "document_id": "a/b? c", "document_key": DOC_KEY }))
            .unwrap();
    let client = client_for(&url, &RecordingSleeper::default());

    client.translate_document_get_status(&handle).await.unwrap();
    client
        .translate_document_download(&handle, temp_path("out.txt"))
        .await
        .unwrap();

    assert_eq!(
        *paths.lock().unwrap(),
        vec![
            "/v2/document/a%2Fb%3F%20c".to_string(),
            "/v2/document/a%2Fb%3F%20c/result".to_string(),
        ]
    );
}

#[tokio::test]
async fn upload_sends_an_unknown_formality_string_as_given() {
    let server = MockServer::start().await;
    mount_upload(&server).await;
    let input = input_file("input.txt", b"content");

    client_for(&server.uri(), &RecordingSleeper::default())
        .translate_document_upload(&input, "DE")
        .formality("very_formal")
        .send()
        .await
        .unwrap();

    let (fields, _) = fields_and_file(upload_parts(&server).await);
    assert_eq!(
        fields,
        pairs(&[("target_lang", "DE"), ("formality", "very_formal")])
    );
}
