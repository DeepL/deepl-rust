//! Offline translation memory tests: each call against wiremock with the exact
//! outgoing request declared, the parsed response, and the argument errors
//! raised before any request.

use std::collections::VecDeque;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::{DateTime, Utc};
use deepl::{
    DeepLClient, Error, Sleeper, TranslationMemoryImport, TranslationMemoryInfo,
    TranslationMemoryJob, TranslationMemoryJobStatus,
};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use wiremock::matchers::{body_json, header, method, path};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

const ID: &str = "a74d88fb-ed2a-4943-a664-a4512398b994";
const JOB_ID: &str = "0f8b6c1e-4d2a-4c77-9a3e-1b5d8c9e2f40";

fn client(server: &MockServer) -> DeepLClient {
    DeepLClient::builder("k")
        .server_url(server.uri())
        .build()
        .unwrap()
}

fn time(s: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
}

fn memory_json() -> Value {
    json!({
        "translation_memory_id": ID,
        "name": "Legal",
        "source_language": "en",
        "target_languages": ["es", "de"],
        "segment_count": 3542,
        "creation_time": "2026-04-01T16:34:25.223Z",
        "updated_time": "2026-08-06T09:12:44.108Z"
    })
}

fn memory(id: &str) -> TranslationMemoryInfo {
    let mut value = memory_json();
    value["translation_memory_id"] = json!(id);
    serde_json::from_value(value).unwrap()
}

fn job(id: &str) -> TranslationMemoryJob {
    serde_json::from_value(json!({
        "job_id": id, "product": "translation_memory", "operation": "export",
        "creation_time": "2026-08-06T15:04:25.223Z", "updated_time": "2026-08-06T15:04:25.223Z",
        "parameters": {}, "results": [{"status": "processing"}]
    }))
    .unwrap()
}

/// Mount one mock for the exact request and return the client.
async fn expect(
    verb: &str,
    url_path: &str,
    body: Option<Value>,
    status: u16,
    response: Option<Value>,
) -> (MockServer, DeepLClient) {
    let server = MockServer::start().await;
    let mut mock = Mock::given(method(verb))
        .and(path(url_path))
        .and(header("Authorization", "DeepL-Auth-Key k"));
    if let Some(body) = body {
        mock = mock.and(body_json(body));
    }
    let mut template = ResponseTemplate::new(status);
    if let Some(response) = response {
        template = template.set_body_json(response);
    }
    mock.respond_with(template).expect(1).mount(&server).await;
    let client = client(&server);
    (server, client)
}

async fn query(server: &MockServer) -> Option<String> {
    let requests = server.received_requests().await.unwrap();
    requests[0].url.query().map(str::to_string)
}

async fn request_body(server: &MockServer) -> Vec<u8> {
    let requests = server.received_requests().await.unwrap();
    requests[0].body.clone()
}

#[tokio::test]
async fn list_sends_no_query_by_default_and_parses_the_memories() {
    let (server, client) = expect(
        "GET",
        "/v3/translation_memories",
        None,
        200,
        Some(json!({
            "translation_memories": [memory_json(), {
                "translation_memory_id": "855d36ab-6112-4ef5-8868-0d69bc4d826a",
                "name": "Medical terms",
                "source_language": "de",
                "target_languages": ["fr"],
                "segment_count": 23
            }],
            "total_count": 2
        })),
    )
    .await;
    let tms = client.list_translation_memories().send().await.unwrap();
    assert_eq!(query(&server).await, None);
    assert_eq!(tms.len(), 2);
    assert_eq!(tms[0].translation_memory_id, ID);
    assert_eq!(tms[0].name, "Legal");
    assert_eq!(tms[0].source_language, "en");
    assert_eq!(tms[0].target_languages, vec!["es", "de"]);
    assert_eq!(tms[0].segment_count, 3542);
    assert_eq!(tms[0].creation_time, Some(time("2026-04-01T16:34:25.223Z")));
    assert_eq!(tms[0].updated_time, Some(time("2026-08-06T09:12:44.108Z")));
    // B8: absent optional fields read as None.
    assert_eq!(tms[1].creation_time, None);
    assert_eq!(tms[1].updated_time, None);
}

#[tokio::test]
async fn list_sends_page_and_page_size() {
    let (server, client) = expect(
        "GET",
        "/v3/translation_memories",
        None,
        200,
        Some(json!({"translation_memories": []})),
    )
    .await;
    let tms = client
        .list_translation_memories()
        .page(2)
        .page_size(100)
        .send()
        .await
        .unwrap();
    assert!(tms.is_empty());
    assert_eq!(
        query(&server).await.as_deref(),
        Some("page=2&page_size=100")
    );
}

#[tokio::test]
async fn get_accepts_the_object_and_encodes_the_id() {
    let (_s, client) = expect(
        "GET",
        "/v3/translation_memories/a%2Fb%3F%20c",
        None,
        200,
        Some(memory_json()),
    )
    .await;
    let fetched = client
        .get_translation_memory(&memory("a/b? c"))
        .await
        .unwrap();
    assert_eq!(fetched.translation_memory_id, ID);
    assert_eq!(fetched.segment_count, 3542);
    assert_eq!(
        fetched.creation_time,
        Some(time("2026-04-01T16:34:25.223Z"))
    );
}

#[tokio::test]
async fn delete_sends_delete() {
    let (_s, client) = expect(
        "DELETE",
        &format!("/v3/translation_memories/{ID}"),
        None,
        204,
        None,
    )
    .await;
    client.delete_translation_memory(ID).await.unwrap();
}

#[tokio::test]
async fn list_segments_parses_the_page() {
    let (server, client) = expect(
        "GET",
        &format!("/v3/translation_memories/{ID}/segments"),
        None,
        200,
        Some(json!({
            "segments": [{
                "source_segment_id": "4f1c2d3e-8a9b-4c5d-9e6f-7a8b9c0d1e2f",
                "source_text": "This agreement is governed by the laws of Germany.",
                "creation_time": "2026-04-01T16:34:25.223Z",
                "updated_time": "2026-04-01T16:34:25.223Z",
                "last_used_time": "2026-08-05T11:02:18.771Z",
                "targets": [{
                    "target_segment_id": "9b8a7c6d-5e4f-4a3b-8c2d-1e0f9a8b7c6d",
                    "target_language": "de",
                    "target_text": "Dieser Vertrag unterliegt dem Recht der Bundesrepublik Deutschland.",
                    "creation_time": "2026-04-01T16:34:25.223Z",
                    "updated_time": "2026-04-01T16:34:25.223Z",
                    "last_used_time": "2026-08-05T11:02:18.771Z"
                }, {
                    "target_segment_id": "2c3d4e5f-6a7b-4c8d-9e0f-1a2b3c4d5e6f",
                    "target_language": "es",
                    "target_text": "Este contrato se rige por las leyes de Alemania."
                }]
            }, {
                "source_segment_id": "7a8b9c0d-1e2f-4a3b-8c4d-5e6f7a8b9c0d",
                "source_text": "Termination requires 30 days written notice.",
                "targets": []
            }],
            "segment_count": 3542,
            "next_page_cursor": "eyJvZmZzZXQiOjUwfQ"
        })),
    )
    .await;
    let page = client
        .list_translation_memory_segments(&memory(ID))
        .send()
        .await
        .unwrap();
    assert_eq!(query(&server).await, None);
    assert_eq!(page.segment_count, 3542);
    assert_eq!(page.next_page_cursor.as_deref(), Some("eyJvZmZzZXQiOjUwfQ"));
    let first = &page.segments[0];
    assert_eq!(
        first.source_segment_id,
        "4f1c2d3e-8a9b-4c5d-9e6f-7a8b9c0d1e2f"
    );
    assert_eq!(
        first.source_text,
        "This agreement is governed by the laws of Germany."
    );
    assert_eq!(first.last_used_time, Some(time("2026-08-05T11:02:18.771Z")));
    assert_eq!(first.targets.len(), 2);
    let de = &first.targets[0];
    assert_eq!(de.target_segment_id, "9b8a7c6d-5e4f-4a3b-8c2d-1e0f9a8b7c6d");
    assert_eq!(de.target_language, "de");
    assert_eq!(
        de.target_text,
        "Dieser Vertrag unterliegt dem Recht der Bundesrepublik Deutschland."
    );
    assert_eq!(de.creation_time, Some(time("2026-04-01T16:34:25.223Z")));
    assert_eq!(de.updated_time, Some(time("2026-04-01T16:34:25.223Z")));
    assert_eq!(de.last_used_time, Some(time("2026-08-05T11:02:18.771Z")));
    // B8: absent optional fields read as None.
    let es = &first.targets[1];
    assert_eq!(
        (es.creation_time, es.updated_time, es.last_used_time),
        (None, None, None)
    );
    let second = &page.segments[1];
    assert_eq!(
        (
            second.creation_time,
            second.updated_time,
            second.last_used_time
        ),
        (None, None, None)
    );
    assert!(second.targets.is_empty());
}

#[tokio::test]
async fn list_segments_sends_the_options_and_reads_the_last_page() {
    let (server, client) = expect(
        "GET",
        &format!("/v3/translation_memories/{ID}/segments"),
        None,
        200,
        Some(json!({"segments": [], "segment_count": 3542})),
    )
    .await;
    let page = client
        .list_translation_memory_segments(ID)
        .page_size(100)
        .page_cursor("eyJvZmZzZXQiOjUwfQ==")
        .filter_text("Vertrag recht")
        .filter_case_sensitive(true)
        .send()
        .await
        .unwrap();
    assert_eq!(
        query(&server).await.as_deref(),
        Some(
            "page_size=100&page_cursor=eyJvZmZzZXQiOjUwfQ%3D%3D\
             &filter_text=Vertrag%20recht&filter_case_sensitive=true"
        )
    );
    assert_eq!(page.next_page_cursor, None);
}

#[tokio::test]
async fn list_segments_sends_false_for_case_insensitive() {
    let (server, client) = expect(
        "GET",
        &format!("/v3/translation_memories/{ID}/segments"),
        None,
        200,
        Some(json!({"segments": [], "segment_count": 0})),
    )
    .await;
    client
        .list_translation_memory_segments(ID)
        .filter_case_sensitive(false)
        .send()
        .await
        .unwrap();
    assert_eq!(
        query(&server).await.as_deref(),
        Some("filter_case_sensitive=false")
    );
}

#[tokio::test]
async fn create_import_sends_only_the_file_by_default() {
    let (_s, client) = expect(
        "POST",
        "/v3/translation_memories/import",
        Some(json!({"source_file": {"file_name": "legal.tmx", "content_length": 1024}})),
        202,
        Some(json!({
            "job_id": JOB_ID,
            "upload_url": "https://assets.deepl.com/upload/0f8b6c1e",
            "expires_at": "2026-08-06T15:34:25.223Z"
        })),
    )
    .await;
    let created = client
        .create_translation_memory_import("legal.tmx", 1024)
        .send()
        .await
        .unwrap();
    assert_eq!(created.job_id, JOB_ID);
    assert_eq!(
        created.upload_url,
        "https://assets.deepl.com/upload/0f8b6c1e"
    );
    assert_eq!(created.expires_at, Some(time("2026-08-06T15:34:25.223Z")));
}

#[tokio::test]
async fn create_import_sends_the_options_and_extra_body_parameters() {
    let (_s, client) = expect(
        "POST",
        "/v3/translation_memories/import",
        Some(json!({
            "source_file": {
                "file_name": "legal.tmx",
                "content_type": "text/xml",
                "content_length": 1024
            },
            "parameters": {"display_name": "Legal"},
            "extra": [1]
        })),
        202,
        Some(json!({"job_id": JOB_ID, "upload_url": "https://assets.deepl.com/upload/x"})),
    )
    .await;
    let created = client
        .create_translation_memory_import("legal.tmx", 1024)
        .content_type("text/xml")
        .display_name("Legal")
        .extra_body_parameters([("extra", json!([1]))])
        .send()
        .await
        .unwrap();
    // B8: an absent optional field reads as None.
    assert_eq!(created.expires_at, None);
}

#[tokio::test]
async fn create_export_reads_a_new_job_from_202() {
    let (server, client) = expect(
        "POST",
        "/v3/translation_memories/a%2Fb%3F%20c/export",
        None,
        202,
        Some(json!({"job_id": JOB_ID, "parameters": {"translation_memory_id": ID}})),
    )
    .await;
    let exported = client
        .create_translation_memory_export(&memory("a/b? c"))
        .await
        .unwrap();
    assert!(request_body(&server).await.is_empty());
    assert_eq!(exported.job_id, JOB_ID);
    assert_eq!(exported.translation_memory_id.as_deref(), Some(ID));
    assert!(!exported.reused_existing);
}

#[tokio::test]
async fn create_export_reads_a_reused_job_from_200() {
    let (_s, client) = expect(
        "POST",
        &format!("/v3/translation_memories/{ID}/export"),
        None,
        200,
        Some(json!({"job_id": JOB_ID})),
    )
    .await;
    let exported = client.create_translation_memory_export(ID).await.unwrap();
    assert!(exported.reused_existing);
    // B8: an absent optional field reads as None.
    assert_eq!(exported.translation_memory_id, None);
}

#[tokio::test]
async fn get_job_flattens_an_import_job() {
    let (_s, client) = expect(
        "GET",
        "/v3/translation_memories/jobs/a%2Fb%3F%20c",
        None,
        200,
        Some(json!({
            "job_id": JOB_ID,
            "product": "translation_memory",
            "operation": "import",
            "creation_time": "2026-08-06T15:04:25.223Z",
            "updated_time": "2026-08-06T15:06:11.418Z",
            "source_file": {"content_type": "application/xml", "content_length": 1024},
            "parameters": {"display_name": "Legal"},
            "results": [{
                "status": "completed",
                "translation_memory_id": ID,
                "skipped_segment_count": 12
            }]
        })),
    )
    .await;
    let job = client
        .get_translation_memory_job(&job("a/b? c"))
        .await
        .unwrap();
    assert_eq!(job.job_id, JOB_ID);
    assert_eq!(job.product, "translation_memory");
    assert_eq!(job.operation, "import");
    assert_eq!(job.creation_time, time("2026-08-06T15:04:25.223Z"));
    assert_eq!(job.updated_time, time("2026-08-06T15:06:11.418Z"));
    assert_eq!(job.display_name.as_deref(), Some("Legal"));
    assert_eq!(job.source_content_type.as_deref(), Some("application/xml"));
    assert_eq!(job.source_content_length, Some(1024));
    assert_eq!(job.translation_memory_id, None);
    assert_eq!(job.status(), Some(&TranslationMemoryJobStatus::Completed));
    assert!(job.done());
    assert!(job.ok());
    let result = job.result().unwrap();
    assert_eq!(result.translation_memory_id.as_deref(), Some(ID));
    assert_eq!(result.skipped_segment_count, Some(12));
    // B8: absent optional fields read as None.
    assert_eq!(result.required_action, None);
    assert_eq!(result.download_url, None);
    assert_eq!(result.expires_at, None);
    assert_eq!(result.error_message, None);
}

#[tokio::test]
async fn get_job_flattens_an_export_job() {
    let (_s, client) = expect(
        "GET",
        &format!("/v3/translation_memories/jobs/{JOB_ID}"),
        None,
        200,
        Some(json!({
            "job_id": JOB_ID,
            "product": "translation_memory",
            "operation": "export",
            "creation_time": "2026-08-06T15:04:25.223Z",
            "updated_time": "2026-08-06T15:05:02.771Z",
            "parameters": {"translation_memory_id": ID},
            "results": [{
                "status": "completed",
                "download_url": "https://assets.deepl.com/download/7c2e5a91",
                "expires_at": "2026-08-06T16:05:02.771Z"
            }]
        })),
    )
    .await;
    let job = client.get_translation_memory_job(JOB_ID).await.unwrap();
    assert_eq!(job.operation, "export");
    assert_eq!(job.translation_memory_id.as_deref(), Some(ID));
    assert_eq!(job.display_name, None);
    assert_eq!(job.source_content_type, None);
    assert_eq!(job.source_content_length, None);
    let result = job.result().unwrap();
    assert_eq!(
        result.download_url.as_deref(),
        Some("https://assets.deepl.com/download/7c2e5a91")
    );
    assert_eq!(result.expires_at, Some(time("2026-08-06T16:05:02.771Z")));
    assert_eq!(result.skipped_segment_count, None);
}

#[tokio::test]
async fn get_job_reads_status_metadata_error_and_unknown_statuses() {
    let job_with = |result: Value| -> TranslationMemoryJob {
        serde_json::from_value(json!({
            "job_id": JOB_ID, "product": "translation_memory", "operation": "import",
            "creation_time": "2026-08-06T15:04:25.223Z",
            "updated_time": "2026-08-06T15:04:25.223Z",
            "parameters": {}, "results": [result]
        }))
        .unwrap()
    };
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(format!("/v3/translation_memories/jobs/{JOB_ID}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "job_id": JOB_ID, "product": "translation_memory", "operation": "import",
            "creation_time": "2026-08-06T15:04:25.223Z",
            "updated_time": "2026-08-06T15:04:25.223Z",
            "parameters": {"display_name": "Legal"},
            "results": [{
                "status": "awaiting_input",
                "status_metadata": {"required_action": "Waiting for upload"}
            }]
        })))
        .expect(1)
        .mount(&server)
        .await;
    let awaiting = client(&server)
        .get_translation_memory_job(JOB_ID)
        .await
        .unwrap();
    assert_eq!(
        awaiting.status(),
        Some(&TranslationMemoryJobStatus::AwaitingInput)
    );
    assert_eq!(
        awaiting.result().unwrap().required_action.as_deref(),
        Some("Waiting for upload")
    );
    assert!(awaiting.ok());
    assert!(!awaiting.done());

    let failed = job_with(json!({
        "status": "failed", "error": {"message": "The uploaded file is not valid TMX."}
    }));
    assert_eq!(failed.status(), Some(&TranslationMemoryJobStatus::Failed));
    assert_eq!(
        failed.result().unwrap().error_message.as_deref(),
        Some("The uploaded file is not valid TMX.")
    );
    assert!(!failed.ok());
    assert!(!failed.done());

    let expired = job_with(json!({"status": "expired"}));
    assert!(!expired.ok());
    assert!(!expired.done());

    let processing = job_with(json!({"status": "processing"}));
    assert_eq!(
        processing.status(),
        Some(&TranslationMemoryJobStatus::Processing)
    );
    assert!(processing.ok());
    assert!(!processing.done());

    // B6: an unknown status is kept, not an error.
    let unknown = job_with(json!({"status": "paused"}));
    assert_eq!(
        unknown.status(),
        Some(&TranslationMemoryJobStatus::from("paused"))
    );
    assert!(unknown.ok());
    assert!(!unknown.done());
}

type Call<'a> = Pin<Box<dyn Future<Output = Result<(), Error>> + 'a>>;

fn call<'a, T>(f: impl Future<Output = Result<T, Error>> + 'a) -> Call<'a> {
    Box::pin(async move { f.await.map(|_| ()) })
}

#[tokio::test]
async fn invalid_arguments_fail_before_any_request() {
    let server = MockServer::start().await;
    let c = client(&server);
    let no_id = memory("");
    let no_job_id = job("");
    let no_upload_url: TranslationMemoryImport =
        serde_json::from_value(json!({"job_id": JOB_ID, "upload_url": ""})).unwrap();

    let cases: Vec<(&str, Call<'_>)> = vec![
        ("get: empty id", call(c.get_translation_memory(""))),
        (
            "get: object without id",
            call(c.get_translation_memory(&no_id)),
        ),
        ("delete: empty id", call(c.delete_translation_memory(""))),
        (
            "delete: object without id",
            call(c.delete_translation_memory(&no_id)),
        ),
        (
            "segments: empty id",
            call(c.list_translation_memory_segments("").send()),
        ),
        (
            "segments: object without id",
            call(c.list_translation_memory_segments(&no_id).send()),
        ),
        (
            "import: empty file name",
            call(c.create_translation_memory_import("", 1024).send()),
        ),
        (
            "import: zero content length",
            call(c.create_translation_memory_import("legal.tmx", 0).send()),
        ),
        (
            "export: empty id",
            call(c.create_translation_memory_export("")),
        ),
        (
            "export: object without id",
            call(c.create_translation_memory_export(&no_id)),
        ),
        ("job: empty id", call(c.get_translation_memory_job(""))),
        (
            "job: object without id",
            call(c.get_translation_memory_job(&no_job_id)),
        ),
        (
            "upload: empty url",
            call(c.upload_translation_memory_file("", TMX).send()),
        ),
        (
            "upload: import without url",
            call(c.upload_translation_memory_file(&no_upload_url, TMX).send()),
        ),
        (
            "wait: empty id",
            call(c.wait_until_translation_memory_job_done("").send()),
        ),
        (
            "wait: object without id",
            call(c.wait_until_translation_memory_job_done(&no_job_id).send()),
        ),
    ];
    for (label, future) in cases {
        let err = future.await.expect_err(label);
        assert!(matches!(err, Error::Argument { .. }), "{label}: {err:?}");
    }
    assert!(server.received_requests().await.unwrap().is_empty());
}

// File transfer, job wait and the file helpers -------------------------------

const TMX: &[u8] = b"<tmx version=\"1.4\"><body/></tmx>";
const UPLOAD_PATH: &str = "/storage/upload";
const DOWNLOAD_PATH: &str = "/storage/download";

/// Records requested waits instead of waiting.
#[derive(Clone, Default)]
struct RecordingSleeper {
    delays: Arc<Mutex<Vec<Duration>>>,
}

impl RecordingSleeper {
    fn delays(&self) -> Vec<Duration> {
        self.delays.lock().unwrap().clone()
    }
}

impl Sleeper for RecordingSleeper {
    fn sleep(&self, dur: Duration) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        self.delays.lock().unwrap().push(dur);
        Box::pin(async {})
    }
}

fn client_with(server: &MockServer, sleeper: &RecordingSleeper) -> DeepLClient {
    DeepLClient::builder("k")
        .server_url(server.uri())
        .sleeper(Arc::new(sleeper.clone()))
        .build()
        .unwrap()
}

/// Answers each request with the next response; the last one repeats.
struct Sequence(Mutex<VecDeque<ResponseTemplate>>);

impl Sequence {
    fn new(responses: impl IntoIterator<Item = ResponseTemplate>) -> Self {
        Self(Mutex::new(responses.into_iter().collect()))
    }
}

impl Respond for Sequence {
    fn respond(&self, _: &Request) -> ResponseTemplate {
        let mut queue = self.0.lock().unwrap();
        if queue.len() > 1 {
            queue.pop_front().unwrap()
        } else {
            queue.front().unwrap().clone()
        }
    }
}

fn job_json(operation: &str, result: Value) -> Value {
    json!({
        "job_id": JOB_ID, "product": "translation_memory", "operation": operation,
        "creation_time": "2026-08-06T15:04:25.223Z", "updated_time": "2026-08-06T15:05:25.223Z",
        "parameters": {}, "results": [result]
    })
}

fn job_status(operation: &str, status: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(job_json(operation, json!({ "status": status })))
}

/// Mount the job status endpoint answering `responses` in order.
async fn mount_job(server: &MockServer, responses: Vec<ResponseTemplate>) {
    Mock::given(method("GET"))
        .and(path(format!("/v3/translation_memories/jobs/{JOB_ID}")))
        .and(header("Authorization", "DeepL-Auth-Key k"))
        .respond_with(Sequence::new(responses))
        .mount(server)
        .await;
}

fn completed_export_json(server: &MockServer) -> Value {
    job_json(
        "export",
        json!({
            "status": "completed",
            "download_url": format!("{}{DOWNLOAD_PATH}?sig=x", server.uri()),
            "expires_at": "2026-08-06T16:05:25.223Z"
        }),
    )
}

fn completed_export(server: &MockServer) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(completed_export_json(server))
}

fn completed_import() -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(job_json(
        "import",
        json!({ "status": "completed", "translation_memory_id": ID, "skipped_segment_count": 0 }),
    ))
}

async fn mount_storage(
    server: &MockServer,
    verb: &str,
    url_path: &str,
    response: ResponseTemplate,
) {
    Mock::given(method(verb))
        .and(path(url_path))
        .respond_with(response)
        .mount(server)
        .await;
}

async fn requests_to(server: &MockServer, url_path: &str) -> Vec<Request> {
    server
        .received_requests()
        .await
        .unwrap()
        .into_iter()
        .filter(|r| r.url.path() == url_path)
        .collect()
}

fn header_value<'a>(request: &'a Request, name: &str) -> Option<&'a str> {
    request.headers.get(name).map(|v| v.to_str().unwrap())
}

/// A path under a fresh temp directory; the file itself does not exist.
fn temp_path(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "deepl-rust-tm-{}-{}",
        std::process::id(),
        fastrand::u64(..)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join(name)
}

fn input_file(name: &str, content: &[u8]) -> PathBuf {
    let path = temp_path(name);
    std::fs::write(&path, content).unwrap();
    path
}

#[tokio::test]
async fn upload_puts_the_file_with_only_the_user_agent() {
    let server = MockServer::start().await;
    mount_storage(&server, "PUT", UPLOAD_PATH, ResponseTemplate::new(200)).await;
    let client = DeepLClient::builder("k")
        .server_url(server.uri())
        .headers([("X-Trace", "1")])
        .send_platform_info(false)
        .app_info("my-app", "1.2.3")
        .build()
        .unwrap();
    let import: TranslationMemoryImport = serde_json::from_value(json!({
        "job_id": JOB_ID,
        "upload_url": format!("{}{UPLOAD_PATH}?X-Amz-Signature=a%20b", server.uri()),
    }))
    .unwrap();

    client
        .upload_translation_memory_file(&import, TMX)
        .send()
        .await
        .unwrap();

    let requests = requests_to(&server, UPLOAD_PATH).await;
    assert_eq!(requests.len(), 1);
    let request = &requests[0];
    assert_eq!(request.method.as_str(), "PUT");
    assert_eq!(request.url.query(), Some("X-Amz-Signature=a%20b"));
    assert_eq!(request.body, TMX);
    assert_eq!(
        header_value(request, "content-type"),
        Some("application/xml")
    );
    assert_eq!(
        header_value(request, "content-length"),
        Some(TMX.len().to_string().as_str())
    );
    assert_eq!(
        header_value(request, "user-agent"),
        Some(concat!(
            "deepl-rust/",
            env!("CARGO_PKG_VERSION"),
            " my-app/1.2.3"
        ))
    );
    assert_eq!(header_value(request, "authorization"), None);
    assert_eq!(header_value(request, "x-trace"), None);
}

#[tokio::test]
async fn upload_takes_the_url_and_a_content_type_and_sends_a_caller_user_agent() {
    let server = MockServer::start().await;
    mount_storage(&server, "PUT", UPLOAD_PATH, ResponseTemplate::new(201)).await;
    let client = DeepLClient::builder("k")
        .server_url(server.uri())
        .headers([("User-Agent", "custom/1"), ("Authorization", "Bearer x")])
        .build()
        .unwrap();

    client
        .upload_translation_memory_file(format!("{}{UPLOAD_PATH}", server.uri()), TMX.to_vec())
        .content_type("text/xml")
        .send()
        .await
        .unwrap();

    let requests = requests_to(&server, UPLOAD_PATH).await;
    assert_eq!(requests.len(), 1);
    assert_eq!(header_value(&requests[0], "content-type"), Some("text/xml"));
    assert_eq!(header_value(&requests[0], "user-agent"), Some("custom/1"));
    assert_eq!(header_value(&requests[0], "authorization"), None);
}

#[tokio::test]
async fn storage_error_answers_are_plain_api_errors() {
    for (status, should_retry, attempts) in [
        (403, false, 1),
        (404, false, 1),
        (429, true, 3),
        (503, true, 3),
    ] {
        let server = MockServer::start().await;
        mount_storage(
            &server,
            "PUT",
            UPLOAD_PATH,
            ResponseTemplate::new(status).set_body_string("<Error><Code>X</Code></Error>"),
        )
        .await;
        let client = DeepLClient::builder("k")
            .server_url(server.uri())
            .max_retries(2)
            .sleeper(Arc::new(RecordingSleeper::default()))
            .build()
            .unwrap();

        let err = client
            .upload_translation_memory_file(format!("{}{UPLOAD_PATH}", server.uri()), TMX)
            .send()
            .await
            .unwrap_err();

        match &err {
            Error::Api {
                status: Some(s),
                message,
                should_retry: retry,
                ..
            } => {
                assert_eq!(*s, status);
                assert_eq!(*retry, should_retry, "{status}");
                assert!(message.contains("<Code>X</Code>"), "{message}");
            }
            other => panic!("{status}: expected Error::Api, got {other:?}"),
        }
        assert_eq!(err.status(), Some(status));
        assert_eq!(
            requests_to(&server, UPLOAD_PATH).await.len(),
            attempts,
            "{status}"
        );
    }
}

#[tokio::test]
async fn wait_polls_every_5_s_until_completed() {
    let server = MockServer::start().await;
    mount_job(
        &server,
        vec![
            job_status("import", "awaiting_input"),
            job_status("import", "processing"),
            job_status("import", "paused"),
            completed_import(),
        ],
    )
    .await;
    let rec = RecordingSleeper::default();

    let job = client_with(&server, &rec)
        .wait_until_translation_memory_job_done(JOB_ID)
        .send()
        .await
        .unwrap();

    assert!(job.done());
    assert_eq!(job.status(), Some(&TranslationMemoryJobStatus::Completed));
    assert_eq!(
        job.result().unwrap().translation_memory_id.as_deref(),
        Some(ID)
    );
    assert_eq!(rec.delays(), vec![Duration::from_secs(5); 3]);
}

#[tokio::test]
async fn wait_returns_the_job_error_message_on_failure() {
    let server = MockServer::start().await;
    mount_job(
        &server,
        vec![
            job_status("import", "processing"),
            ResponseTemplate::new(200).set_body_json(job_json(
                "import",
                json!({"status": "failed", "error": {"message": "Invalid TMX"}}),
            )),
        ],
    )
    .await;

    let err = client_with(&server, &RecordingSleeper::default())
        .wait_until_translation_memory_job_done(&job(JOB_ID))
        .send()
        .await
        .unwrap_err();

    assert!(
        matches!(&err, Error::Api { status: None, message, should_retry: false, .. } if message == "Invalid TMX"),
        "{err:?}"
    );
}

#[tokio::test]
async fn wait_names_the_status_of_a_job_that_expired_without_a_message() {
    let server = MockServer::start().await;
    mount_job(&server, vec![job_status("export", "expired")]).await;

    let err = client_with(&server, &RecordingSleeper::default())
        .wait_until_translation_memory_job_done(JOB_ID)
        .send()
        .await
        .unwrap_err();

    assert!(
        matches!(&err, Error::Api { message, .. } if message == "translation memory job expired"),
        "{err:?}"
    );
}

#[tokio::test]
async fn wait_with_the_largest_timeout_returns_a_completed_job() {
    let server = MockServer::start().await;
    mount_job(&server, vec![completed_import()]).await;

    let job = client_with(&server, &RecordingSleeper::default())
        .wait_until_translation_memory_job_done(JOB_ID)
        .timeout(Duration::MAX)
        .send()
        .await
        .unwrap();

    assert!(job.done());
}

#[tokio::test]
async fn wait_timeout_cuts_the_last_sleep_and_fails() {
    let server = MockServer::start().await;
    mount_job(&server, vec![job_status("export", "processing")]).await;
    let rec = RecordingSleeper::default();

    let err = client_with(&server, &rec)
        .wait_until_translation_memory_job_done(JOB_ID)
        .timeout(Duration::ZERO)
        .send()
        .await
        .unwrap_err();

    assert!(
        matches!(&err, Error::Api { status: None, message, .. } if message.contains("timeout")),
        "{err:?}"
    );
    assert!(rec.delays().is_empty());
    assert_eq!(server.received_requests().await.unwrap().len(), 1);

    // The sleep is cut to a timeout shorter than the poll interval.
    let start = std::time::Instant::now();
    client(&server)
        .wait_until_translation_memory_job_done(JOB_ID)
        .timeout(Duration::from_millis(300))
        .send()
        .await
        .unwrap_err();
    assert!(
        start.elapsed() < Duration::from_secs(2),
        "{:?}",
        start.elapsed()
    );
    assert_eq!(server.received_requests().await.unwrap().len(), 3);
}

#[tokio::test]
async fn download_writes_the_export_without_the_auth_header() {
    let server = MockServer::start().await;
    mount_storage(
        &server,
        "GET",
        DOWNLOAD_PATH,
        ResponseTemplate::new(200).set_body_bytes(TMX),
    )
    .await;
    let completed: TranslationMemoryJob =
        serde_json::from_value(completed_export_json(&server)).unwrap();
    let output = temp_path("export.tmx");

    client(&server)
        .download_translation_memory_export(&completed, &output)
        .await
        .unwrap();

    assert_eq!(std::fs::read(&output).unwrap(), TMX);
    let requests = requests_to(&server, DOWNLOAD_PATH).await;
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].url.query(), Some("sig=x"));
    assert_eq!(header_value(&requests[0], "authorization"), None);
}

#[tokio::test]
async fn download_fails_before_any_request_without_url_or_with_an_existing_output() {
    let server = MockServer::start().await;
    let processing = job(JOB_ID);
    let output = temp_path("export.tmx");

    let err = client(&server)
        .download_translation_memory_export(&processing, &output)
        .await
        .unwrap_err();
    assert!(
        matches!(&err, Error::Api { status: None, message, .. } if message.contains("no download URL")),
        "{err:?}"
    );
    assert!(!output.exists());

    let completed: TranslationMemoryJob =
        serde_json::from_value(completed_export_json(&server)).unwrap();
    let existing = input_file("existing.tmx", b"keep");
    let err = client(&server)
        .download_translation_memory_export(&completed, &existing)
        .await
        .unwrap_err();
    assert!(matches!(&err, Error::Io { .. }), "{err:?}");
    assert_eq!(std::fs::read(&existing).unwrap(), b"keep");
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn download_error_answer_is_a_plain_api_error_and_removes_the_output() {
    let server = MockServer::start().await;
    mount_storage(&server, "GET", DOWNLOAD_PATH, ResponseTemplate::new(404)).await;
    let completed: TranslationMemoryJob =
        serde_json::from_value(completed_export_json(&server)).unwrap();
    let output = temp_path("export.tmx");

    let err = client(&server)
        .download_translation_memory_export(&completed, &output)
        .await
        .unwrap_err();

    assert!(
        matches!(
            &err,
            Error::Api {
                status: Some(404),
                should_retry: false,
                ..
            }
        ),
        "{err:?}"
    );
    assert!(!output.exists());
}

/// Mount the import create endpoint for the exact body; uploads go to the same server.
async fn mount_create_import(server: &MockServer, body: Value) {
    Mock::given(method("POST"))
        .and(path("/v3/translation_memories/import"))
        .and(header("Authorization", "DeepL-Auth-Key k"))
        .and(body_json(body))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({
            "job_id": JOB_ID,
            "upload_url": format!("{}{UPLOAD_PATH}", server.uri()),
            "expires_at": "2026-08-06T16:04:25.223Z"
        })))
        .expect(1)
        .mount(server)
        .await;
}

#[tokio::test]
async fn import_from_filepath_creates_uploads_and_waits() {
    let server = MockServer::start().await;
    mount_create_import(
        &server,
        json!({"source_file": {"file_name": "legal.tmx", "content_length": TMX.len()}}),
    )
    .await;
    mount_storage(&server, "PUT", UPLOAD_PATH, ResponseTemplate::new(200)).await;
    mount_job(
        &server,
        vec![job_status("import", "awaiting_input"), completed_import()],
    )
    .await;
    let rec = RecordingSleeper::default();
    let input = input_file("legal.tmx", TMX);

    let job = client_with(&server, &rec)
        .import_translation_memory_from_filepath(&input)
        .send()
        .await
        .unwrap();

    assert!(job.done());
    assert_eq!(
        job.result().unwrap().translation_memory_id.as_deref(),
        Some(ID)
    );
    let uploads = requests_to(&server, UPLOAD_PATH).await;
    assert_eq!(uploads.len(), 1);
    assert_eq!(uploads[0].body, TMX);
    assert_eq!(
        header_value(&uploads[0], "content-type"),
        Some("application/xml")
    );
    assert_eq!(rec.delays(), vec![Duration::from_secs(5)]);
}

#[tokio::test]
async fn import_from_filepath_sends_the_options() {
    let server = MockServer::start().await;
    mount_create_import(
        &server,
        json!({
            "source_file": {"file_name": "legal.tmx", "content_type": "text/xml", "content_length": TMX.len()},
            "parameters": {"display_name": "Legal"},
            "extra": true
        }),
    )
    .await;
    mount_storage(&server, "PUT", UPLOAD_PATH, ResponseTemplate::new(200)).await;
    mount_job(&server, vec![job_status("import", "processing")]).await;
    let input = input_file("legal.tmx", TMX);

    let err = client_with(&server, &RecordingSleeper::default())
        .import_translation_memory_from_filepath(&input)
        .content_type("text/xml")
        .display_name("Legal")
        .extra_body_parameters([("extra", json!(true))])
        .timeout(Duration::ZERO)
        .send()
        .await
        .unwrap_err();

    // The timeout ends the wait after one status request.
    let Error::TranslationMemoryJob {
        job_id,
        job,
        cause: source,
        ..
    } = &err
    else {
        panic!("expected Error::TranslationMemoryJob, got {err:?}")
    };
    assert_eq!(job_id.as_deref(), Some(JOB_ID));
    assert_eq!(
        job.as_ref().and_then(|j| j.status().cloned()),
        Some(TranslationMemoryJobStatus::Processing)
    );
    assert!(
        matches!(**source, Error::Api { status: None, .. }),
        "{source:?}"
    );
    let uploads = requests_to(&server, UPLOAD_PATH).await;
    assert_eq!(header_value(&uploads[0], "content-type"), Some("text/xml"));
}

#[tokio::test]
async fn import_from_filepath_input_errors() {
    let server = MockServer::start().await;
    let c = client(&server);

    let missing = temp_path("missing.tmx");
    let err = c
        .import_translation_memory_from_filepath(&missing)
        .send()
        .await
        .unwrap_err();
    assert!(matches!(&err, Error::Argument { .. }), "{err:?}");

    let empty = input_file("empty.tmx", b"");
    let err = c
        .import_translation_memory_from_filepath(&empty)
        .send()
        .await
        .unwrap_err();
    assert!(
        matches!(&err, Error::TranslationMemoryJob { job_id: None, job: None, cause: source, .. }
            if matches!(**source, Error::Argument { .. })),
        "{err:?}"
    );

    let directory = temp_path("dir.tmx");
    std::fs::create_dir(&directory).unwrap();
    let err = c
        .import_translation_memory_from_filepath(&directory)
        .send()
        .await
        .unwrap_err();
    assert!(
        matches!(&err, Error::TranslationMemoryJob { job_id: None, job: None, cause: source, .. }
            if matches!(**source, Error::Io { .. })),
        "{err:?}"
    );
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn import_from_filepath_wraps_an_upload_failure_with_the_job_id() {
    let server = MockServer::start().await;
    mount_create_import(
        &server,
        json!({"source_file": {"file_name": "legal.tmx", "content_length": TMX.len()}}),
    )
    .await;
    mount_storage(&server, "PUT", UPLOAD_PATH, ResponseTemplate::new(503)).await;
    let input = input_file("legal.tmx", TMX);
    let client = DeepLClient::builder("k")
        .server_url(server.uri())
        .max_retries(0)
        .build()
        .unwrap();

    let err = client
        .import_translation_memory_from_filepath(&input)
        .send()
        .await
        .unwrap_err();

    assert!(
        matches!(&err, Error::TranslationMemoryJob { job_id: Some(id), job: None, .. } if id == JOB_ID),
        "{err:?}"
    );
    assert_eq!(err.status(), Some(503));
    assert!(err.should_retry());
}

#[tokio::test]
async fn export_to_filepath_creates_waits_and_downloads() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(format!("/v3/translation_memories/{ID}/export")))
        .and(header("Authorization", "DeepL-Auth-Key k"))
        .respond_with(ResponseTemplate::new(202).set_body_json(json!({
            "job_id": JOB_ID, "parameters": {"translation_memory_id": ID}
        })))
        .expect(1)
        .mount(&server)
        .await;
    mount_job(
        &server,
        vec![
            job_status("export", "processing"),
            completed_export(&server),
        ],
    )
    .await;
    mount_storage(
        &server,
        "GET",
        DOWNLOAD_PATH,
        ResponseTemplate::new(200).set_body_bytes(TMX),
    )
    .await;
    let rec = RecordingSleeper::default();
    let output = temp_path("export.tmx");

    let job = client_with(&server, &rec)
        .export_translation_memory_to_filepath(&memory(ID), &output)
        .send()
        .await
        .unwrap();

    assert!(job.done());
    assert_eq!(std::fs::read(&output).unwrap(), TMX);
    assert_eq!(rec.delays(), vec![Duration::from_secs(5)]);
    let downloads = requests_to(&server, DOWNLOAD_PATH).await;
    assert_eq!(header_value(&downloads[0], "authorization"), None);
}

#[tokio::test]
async fn export_to_filepath_checks_the_output_before_any_request() {
    let server = MockServer::start().await;
    let existing = input_file("existing.tmx", b"keep");

    let err = client(&server)
        .export_translation_memory_to_filepath(ID, &existing)
        .send()
        .await
        .unwrap_err();

    assert!(
        matches!(&err, Error::TranslationMemoryJob { job_id: None, job: None, cause: source, .. }
            if matches!(**source, Error::Io { .. })),
        "{err:?}"
    );
    assert_eq!(std::fs::read(&existing).unwrap(), b"keep");

    let output = temp_path("export.tmx");
    let err = client(&server)
        .export_translation_memory_to_filepath("", &output)
        .send()
        .await
        .unwrap_err();
    assert!(
        matches!(&err, Error::TranslationMemoryJob { job_id: None, cause: source, .. }
            if matches!(**source, Error::Argument { .. })),
        "{err:?}"
    );
    assert!(!output.exists());
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn export_to_filepath_wraps_a_failed_job_and_removes_the_output() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(format!("/v3/translation_memories/{ID}/export")))
        .respond_with(ResponseTemplate::new(202).set_body_json(json!({"job_id": JOB_ID})))
        .mount(&server)
        .await;
    mount_job(
        &server,
        vec![ResponseTemplate::new(200).set_body_json(job_json(
            "export",
            json!({"status": "failed", "error": {"message": "Export failed"}}),
        ))],
    )
    .await;
    let output = temp_path("export.tmx");

    let err = client_with(&server, &RecordingSleeper::default())
        .export_translation_memory_to_filepath(ID, &output)
        .send()
        .await
        .unwrap_err();

    let Error::TranslationMemoryJob {
        job_id,
        job,
        cause: source,
        ..
    } = &err
    else {
        panic!("expected Error::TranslationMemoryJob, got {err:?}")
    };
    assert_eq!(job_id.as_deref(), Some(JOB_ID));
    assert!(!job.as_ref().unwrap().ok());
    assert!(
        matches!(&**source, Error::Api { message, .. } if message == "Export failed"),
        "{source:?}"
    );
    assert!(!output.exists());
}

fn export_job_downloading_from(url: &str) -> TranslationMemoryJob {
    serde_json::from_value(job_json(
        "export",
        json!({ "status": "completed", "download_url": url }),
    ))
    .unwrap()
}

#[tokio::test]
async fn download_retries_a_5xx_answer() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(DOWNLOAD_PATH))
        .respond_with(Sequence::new([
            ResponseTemplate::new(503),
            ResponseTemplate::new(200).set_body_bytes(TMX),
        ]))
        .mount(&server)
        .await;
    let rec = RecordingSleeper::default();
    let output = temp_path("export.tmx");

    client_with(&server, &rec)
        .download_translation_memory_export(
            &export_job_downloading_from(&format!("{}{DOWNLOAD_PATH}", server.uri())),
            &output,
        )
        .await
        .unwrap();

    assert_eq!(std::fs::read(&output).unwrap(), TMX);
    assert_eq!(requests_to(&server, DOWNLOAD_PATH).await.len(), 2);
    assert_eq!(rec.delays().len(), 1);
}

/// A raw HTTP server that answers the first request with `first` and every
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
                // A GET has no body: the request ends with its headers.
                let mut request = Vec::new();
                let mut buf = [0u8; 4096];
                while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                    match socket.read(&mut buf).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => request.extend_from_slice(&buf[..n]),
                    }
                }
                let _ = socket.write_all(if n == 0 { first } else { rest }).await;
                let _ = socket.shutdown().await;
            });
        }
    });
    (format!("http://{addr}"), count)
}

#[tokio::test]
async fn download_retries_a_cut_off_body_from_the_start() {
    let (url, count) = sequence_server(
        b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\npartial-",
        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
    )
    .await;
    let rec = RecordingSleeper::default();
    let client = DeepLClient::builder("k")
        .server_url(&url)
        .sleeper(Arc::new(rec.clone()))
        .build()
        .unwrap();
    let output = temp_path("export.tmx");

    client
        .download_translation_memory_export(
            &export_job_downloading_from(&format!("{url}{DOWNLOAD_PATH}")),
            &output,
        )
        .await
        .unwrap();

    assert_eq!(count.load(Ordering::SeqCst), 2);
    // Shorter than the cut-off first body, so nothing of it may remain.
    assert_eq!(std::fs::read_to_string(&output).unwrap(), "ok");
}
