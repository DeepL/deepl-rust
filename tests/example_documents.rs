//! Offline example document tests: each call against wiremock with the exact
//! outgoing request declared, the parsed response, and the argument errors
//! raised before any request.

use std::collections::VecDeque;
use std::error::Error as _;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::{DateTime, Utc};
use deepl::{
    DeepLClient, Error, ExampleDocumentImport, ExampleDocumentInfo, ExampleDocumentJob,
    ExampleDocumentJobStatus, Sleeper,
};
use serde_json::{json, Value};
use wiremock::matchers::{body_json, header, method, path};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

const ID: &str = "32f1815a-be0b-4ed8-9e73-d375f0131295";
const JOB_ID: &str = "31909c14-3f7e-4a1f-8b08-38f04ced7f45";
const CONTENT: &[u8] = b"Liebe Mitglieder, willkommen.";
const UPLOAD_PATH: &str = "/storage/upload";

fn client(server: &MockServer) -> DeepLClient {
    DeepLClient::builder("k")
        .server_url(server.uri())
        .build()
        .unwrap()
}

fn time(s: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
}

fn document_json(id: &str) -> Value {
    json!({
        "example_document_id": id,
        "name": "Member newsletter",
        "source_language": "de",
        "creation_time": "2026-11-19T09:38:46.107Z"
    })
}

fn document(id: &str) -> ExampleDocumentInfo {
    serde_json::from_value(document_json(id)).unwrap()
}

fn job_json(result: Value) -> Value {
    json!({
        "job_id": JOB_ID, "product": "example_document", "operation": "import",
        "creation_time": "2026-11-19T09:37:09.355Z", "updated_time": "2026-11-19T09:38:46.107Z",
        "parameters": {}, "results": [result]
    })
}

fn job(id: &str) -> ExampleDocumentJob {
    let mut value = job_json(json!({"status": "processing"}));
    value["job_id"] = json!(id);
    serde_json::from_value(value).unwrap()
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

#[tokio::test]
async fn list_sends_no_query_by_default_and_parses_the_documents() {
    let (server, client) = expect(
        "GET",
        "/v3/example_documents",
        None,
        200,
        Some(json!({
            "example_documents": [document_json(ID), document_json("2c4f8a16")],
            "total_count": 2
        })),
    )
    .await;
    let documents = client.list_example_documents().send().await.unwrap();
    assert_eq!(query(&server).await, None);
    assert_eq!(documents.len(), 2);
    assert_eq!(documents[0].example_document_id, ID);
    assert_eq!(documents[0].name, "Member newsletter");
    assert_eq!(documents[0].source_language, "de");
    assert_eq!(documents[0].creation_time, time("2026-11-19T09:38:46.107Z"));
    assert_eq!(documents[1].example_document_id, "2c4f8a16");
}

#[tokio::test]
async fn list_sends_page_and_page_size() {
    let (server, client) = expect(
        "GET",
        "/v3/example_documents",
        None,
        200,
        Some(json!({"example_documents": []})),
    )
    .await;
    let documents = client
        .list_example_documents()
        .page(2)
        .page_size(25)
        .send()
        .await
        .unwrap();
    assert!(documents.is_empty());
    assert_eq!(query(&server).await.as_deref(), Some("page=2&page_size=25"));
}

#[tokio::test]
async fn get_accepts_the_object_and_encodes_the_id() {
    let (_s, client) = expect(
        "GET",
        "/v3/example_documents/a%2Fb%3F%20c",
        None,
        200,
        Some(document_json(ID)),
    )
    .await;
    let fetched = client
        .get_example_document(&document("a/b? c"))
        .await
        .unwrap();
    assert_eq!(fetched, document(ID));
}

#[tokio::test]
async fn get_maps_404_to_not_found() {
    let (_s, client) = expect(
        "GET",
        &format!("/v3/example_documents/{ID}"),
        None,
        404,
        Some(json!({"message": "Not found"})),
    )
    .await;
    let err = client.get_example_document(ID).await.unwrap_err();
    assert!(matches!(err, Error::NotFound { .. }), "{err:?}");
}

#[tokio::test]
async fn delete_sends_delete() {
    let (_s, client) = expect(
        "DELETE",
        &format!("/v3/example_documents/{ID}"),
        None,
        204,
        None,
    )
    .await;
    client.delete_example_document(ID).await.unwrap();
}

#[tokio::test]
async fn create_import_sends_only_the_file_by_default() {
    let (_s, client) = expect(
        "POST",
        "/v3/example_documents/import",
        Some(json!({"source_file": {"file_name": "newsletter.txt", "content_length": 1070}})),
        202,
        Some(json!({
            "job_id": JOB_ID,
            "upload_url": "https://assets.deepl.com/upload/31909c14",
            "expires_at": "2026-11-19T09:52:09.410Z"
        })),
    )
    .await;
    let created = client
        .create_example_document_import("newsletter.txt", 1070)
        .send()
        .await
        .unwrap();
    assert_eq!(created.job_id, JOB_ID);
    assert_eq!(
        created.upload_url,
        "https://assets.deepl.com/upload/31909c14"
    );
    assert_eq!(created.expires_at, Some(time("2026-11-19T09:52:09.410Z")));
}

#[tokio::test]
async fn create_import_sends_the_options_and_extra_body_parameters() {
    let (_s, client) = expect(
        "POST",
        "/v3/example_documents/import",
        Some(json!({
            "source_file": {
                "file_name": "newsletter.txt",
                "content_type": "text/plain",
                "content_length": 1070
            },
            "parameters": {"display_name": "Member newsletter"},
            "extra": [1]
        })),
        202,
        Some(json!({"job_id": JOB_ID, "upload_url": "https://assets.deepl.com/upload/x"})),
    )
    .await;
    let created = client
        .create_example_document_import("newsletter.txt", 1070)
        .content_type("text/plain")
        .display_name("Member newsletter")
        .extra_body_parameters([("extra", json!([1]))])
        .send()
        .await
        .unwrap();
    assert_eq!(created.expires_at, None);
}

#[tokio::test]
async fn create_import_maps_456_to_quota_exceeded() {
    let (_s, client) = expect(
        "POST",
        "/v3/example_documents/import",
        None,
        456,
        Some(json!({"message": "Example document limit reached"})),
    )
    .await;
    let err = client
        .create_example_document_import("newsletter.txt", 1070)
        .send()
        .await
        .unwrap_err();
    assert!(matches!(err, Error::QuotaExceeded { .. }), "{err:?}");
}

#[tokio::test]
async fn get_job_flattens_a_completed_job() {
    let (_s, client) = expect(
        "GET",
        "/v3/example_documents/jobs/a%2Fb%3F%20c",
        None,
        200,
        Some(json!({
            "job_id": JOB_ID,
            "product": "example_document",
            "operation": "import",
            "creation_time": "2026-11-19T09:37:09.355Z",
            "updated_time": "2026-11-19T09:38:46.107Z",
            "source_file": {"content_type": "text/plain", "content_length": 1070},
            "parameters": {"display_name": "Member newsletter"},
            "results": [{
                "status": "completed",
                "example_document_id": ID,
                "skipped_chunk_count": 3
            }]
        })),
    )
    .await;
    let job = client
        .get_example_document_job(&job("a/b? c"))
        .await
        .unwrap();
    assert_eq!(job.job_id, JOB_ID);
    assert_eq!(job.product, "example_document");
    assert_eq!(job.operation, "import");
    assert_eq!(job.creation_time, time("2026-11-19T09:37:09.355Z"));
    assert_eq!(job.updated_time, time("2026-11-19T09:38:46.107Z"));
    assert_eq!(job.display_name.as_deref(), Some("Member newsletter"));
    assert_eq!(job.source_content_type.as_deref(), Some("text/plain"));
    assert_eq!(job.source_content_length, Some(1070));
    assert_eq!(job.status(), Some(&ExampleDocumentJobStatus::Completed));
    assert!(job.done());
    assert!(job.ok());
    let result = job.result().unwrap();
    assert_eq!(result.example_document_id.as_deref(), Some(ID));
    // A non-zero count is not a failure.
    assert_eq!(result.skipped_chunk_count, Some(3));
    assert_eq!(result.required_action, None);
    assert_eq!(result.error_message, None);
}

#[tokio::test]
async fn get_job_reads_status_metadata_error_and_unknown_statuses() {
    let cases = [
        (
            json!({"status": "awaiting_input", "status_metadata": {"required_action": "Waiting for upload"}}),
            ExampleDocumentJobStatus::AwaitingInput,
            true,
        ),
        (
            json!({"status": "failed", "error": {"message": "The uploaded document could not be read."}}),
            ExampleDocumentJobStatus::Failed,
            false,
        ),
        (
            json!({"status": "expired"}),
            ExampleDocumentJobStatus::Expired,
            false,
        ),
    ];
    for (result, status, ok) in cases {
        let (_s, client) = expect(
            "GET",
            &format!("/v3/example_documents/jobs/{JOB_ID}"),
            None,
            200,
            Some(job_json(result)),
        )
        .await;
        let job = client.get_example_document_job(JOB_ID).await.unwrap();
        assert_eq!(job.status(), Some(&status));
        assert_eq!(job.ok(), ok, "{status:?}");
        assert!(!job.done());
        match status {
            ExampleDocumentJobStatus::AwaitingInput => assert_eq!(
                job.result().unwrap().required_action.as_deref(),
                Some("Waiting for upload")
            ),
            ExampleDocumentJobStatus::Failed => assert_eq!(
                job.result().unwrap().error_message.as_deref(),
                Some("The uploaded document could not be read.")
            ),
            _ => {}
        }
    }

    let (_s, client) = expect(
        "GET",
        &format!("/v3/example_documents/jobs/{JOB_ID}"),
        None,
        200,
        Some(job_json(json!({"status": "queued"}))),
    )
    .await;
    let job = client.get_example_document_job(JOB_ID).await.unwrap();
    let status = job.status().unwrap();
    assert!(matches!(status, ExampleDocumentJobStatus::Unknown(_)));
    assert_eq!(status.as_str(), "queued");
    assert!(job.ok());
}

type Call<'a> = Pin<Box<dyn Future<Output = Result<(), Error>> + 'a>>;

fn call<'a, T>(f: impl Future<Output = Result<T, Error>> + 'a) -> Call<'a> {
    Box::pin(async move { f.await.map(|_| ()) })
}

#[tokio::test]
async fn invalid_arguments_fail_before_any_request() {
    let server = MockServer::start().await;
    let c = client(&server);
    let no_id = document("");
    let no_job_id = job("");
    let no_upload_url: ExampleDocumentImport =
        serde_json::from_value(json!({"job_id": JOB_ID, "upload_url": ""})).unwrap();

    let cases: Vec<(&str, Call<'_>)> = vec![
        ("get: empty id", call(c.get_example_document(""))),
        (
            "get: object without id",
            call(c.get_example_document(&no_id)),
        ),
        ("delete: empty id", call(c.delete_example_document(""))),
        (
            "delete: object without id",
            call(c.delete_example_document(&no_id)),
        ),
        (
            "import: empty file name",
            call(c.create_example_document_import("", 1070).send()),
        ),
        (
            "import: zero content length",
            call(c.create_example_document_import("newsletter.txt", 0).send()),
        ),
        ("job: empty id", call(c.get_example_document_job(""))),
        (
            "job: object without id",
            call(c.get_example_document_job(&no_job_id)),
        ),
        (
            "upload: empty url",
            call(c.upload_example_document_file("", CONTENT).send()),
        ),
        (
            "upload: import without url",
            call(
                c.upload_example_document_file(&no_upload_url, CONTENT)
                    .send(),
            ),
        ),
        (
            "wait: empty id",
            call(c.wait_until_example_document_job_done("").send()),
        ),
        (
            "wait: object without id",
            call(c.wait_until_example_document_job_done(&no_job_id).send()),
        ),
    ];
    for (label, future) in cases {
        let err = future.await.expect_err(label);
        assert!(matches!(err, Error::Argument { .. }), "{label}: {err:?}");
    }
    assert!(server.received_requests().await.unwrap().is_empty());
}

// Upload, job wait and the file helper ---------------------------------------

/// Records requested waits instead of waiting.
#[derive(Clone, Default)]
struct RecordingSleeper {
    delays: Arc<Mutex<Vec<Duration>>>,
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

fn job_status(result: Value) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(job_json(result))
}

/// Mount the job status endpoint answering `responses` in order.
async fn mount_job(server: &MockServer, responses: Vec<ResponseTemplate>) {
    Mock::given(method("GET"))
        .and(path(format!("/v3/example_documents/jobs/{JOB_ID}")))
        .and(header("Authorization", "DeepL-Auth-Key k"))
        .respond_with(Sequence(Mutex::new(responses.into_iter().collect())))
        .mount(server)
        .await;
}

async fn mount_upload(server: &MockServer, response: ResponseTemplate) {
    Mock::given(method("PUT"))
        .and(path(UPLOAD_PATH))
        .respond_with(response)
        .mount(server)
        .await;
}

async fn mount_create_import(server: &MockServer, body: Value) {
    Mock::given(method("POST"))
        .and(path("/v3/example_documents/import"))
        .and(header("Authorization", "DeepL-Auth-Key k"))
        .and(body_json(body))
        .respond_with(ResponseTemplate::new(202).set_body_json(json!({
            "job_id": JOB_ID,
            "upload_url": format!("{}{UPLOAD_PATH}", server.uri()),
            "expires_at": "2026-11-19T09:52:09.410Z"
        })))
        .expect(1)
        .mount(server)
        .await;
}

async fn uploads(server: &MockServer) -> Vec<Request> {
    server
        .received_requests()
        .await
        .unwrap()
        .into_iter()
        .filter(|r| r.url.path() == UPLOAD_PATH)
        .collect()
}

fn header_value<'a>(request: &'a Request, name: &str) -> Option<&'a str> {
    request.headers.get(name).map(|v| v.to_str().unwrap())
}

/// A path under a fresh temp directory; the file itself does not exist.
fn temp_path(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "deepl-rust-ed-{}-{}",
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
async fn upload_puts_the_file_as_octet_stream_without_the_auth_header() {
    let server = MockServer::start().await;
    mount_upload(&server, ResponseTemplate::new(200)).await;
    let import: ExampleDocumentImport = serde_json::from_value(json!({
        "job_id": JOB_ID, "upload_url": format!("{}{UPLOAD_PATH}", server.uri())
    }))
    .unwrap();
    client(&server)
        .upload_example_document_file(&import, CONTENT)
        .send()
        .await
        .unwrap();
    client(&server)
        .upload_example_document_file(import.upload_url.as_str(), CONTENT)
        .content_type("text/plain")
        .send()
        .await
        .unwrap();
    let uploads = uploads(&server).await;
    assert_eq!(uploads.len(), 2);
    assert_eq!(uploads[0].body, CONTENT);
    assert_eq!(header_value(&uploads[0], "authorization"), None);
    assert_eq!(
        header_value(&uploads[0], "content-type"),
        Some("application/octet-stream")
    );
    assert_eq!(
        header_value(&uploads[1], "content-type"),
        Some("text/plain")
    );
}

#[tokio::test]
async fn upload_error_answer_is_a_plain_api_error() {
    let server = MockServer::start().await;
    mount_upload(&server, ResponseTemplate::new(404)).await;
    let err = client(&server)
        .upload_example_document_file(format!("{}{UPLOAD_PATH}", server.uri()), CONTENT)
        .send()
        .await
        .unwrap_err();
    assert!(
        matches!(&err, Error::Api { status: Some(404), message, .. }
            if message.contains("example document file")),
        "{err:?}"
    );
}

#[tokio::test]
async fn wait_polls_every_5_s_until_completed() {
    let server = MockServer::start().await;
    mount_job(
        &server,
        vec![
            job_status(json!({"status": "awaiting_input"})),
            job_status(json!({"status": "processing"})),
            job_status(json!({"status": "completed", "example_document_id": ID})),
        ],
    )
    .await;
    let rec = RecordingSleeper::default();
    let job = client_with(&server, &rec)
        .wait_until_example_document_job_done(JOB_ID)
        .send()
        .await
        .unwrap();
    assert!(job.done());
    assert_eq!(*rec.delays.lock().unwrap(), vec![Duration::from_secs(5); 2]);
}

#[tokio::test]
async fn wait_returns_the_job_error_message_or_the_status() {
    let server = MockServer::start().await;
    mount_job(
        &server,
        vec![job_status(
            json!({"status": "failed", "error": {"message": "The document is too large to import."}}),
        )],
    )
    .await;
    let err = client(&server)
        .wait_until_example_document_job_done(JOB_ID)
        .send()
        .await
        .unwrap_err();
    assert!(
        matches!(&err, Error::Api { status: None, message, .. }
            if message == "The document is too large to import."),
        "{err:?}"
    );

    let server = MockServer::start().await;
    mount_job(&server, vec![job_status(json!({"status": "expired"}))]).await;
    let err = client(&server)
        .wait_until_example_document_job_done(JOB_ID)
        .send()
        .await
        .unwrap_err();
    assert!(
        matches!(&err, Error::Api { message, .. } if message == "example document job expired"),
        "{err:?}"
    );
}

#[tokio::test]
async fn import_from_filepath_creates_uploads_and_waits() {
    let server = MockServer::start().await;
    mount_create_import(
        &server,
        json!({"source_file": {"file_name": "newsletter.txt", "content_length": CONTENT.len()}}),
    )
    .await;
    mount_upload(&server, ResponseTemplate::new(200)).await;
    mount_job(
        &server,
        vec![
            job_status(json!({"status": "awaiting_input"})),
            job_status(
                json!({"status": "completed", "example_document_id": ID, "skipped_chunk_count": 0}),
            ),
        ],
    )
    .await;
    let rec = RecordingSleeper::default();
    let input = input_file("newsletter.txt", CONTENT);

    let job = client_with(&server, &rec)
        .import_example_document_from_filepath(&input)
        .send()
        .await
        .unwrap();

    assert_eq!(
        job.result().unwrap().example_document_id.as_deref(),
        Some(ID)
    );
    let uploads = uploads(&server).await;
    assert_eq!(uploads.len(), 1);
    assert_eq!(uploads[0].body, CONTENT);
    assert_eq!(
        header_value(&uploads[0], "content-type"),
        Some("application/octet-stream")
    );
    assert_eq!(*rec.delays.lock().unwrap(), vec![Duration::from_secs(5)]);
}

#[tokio::test]
async fn import_from_filepath_sends_the_options_and_wraps_the_failure() {
    let server = MockServer::start().await;
    mount_create_import(
        &server,
        json!({
            "source_file": {"file_name": "newsletter.txt", "content_type": "text/plain", "content_length": CONTENT.len()},
            "parameters": {"display_name": "Member newsletter"},
            "extra": true
        }),
    )
    .await;
    mount_upload(&server, ResponseTemplate::new(200)).await;
    mount_job(&server, vec![job_status(json!({"status": "processing"}))]).await;
    let input = input_file("newsletter.txt", CONTENT);

    let err = client_with(&server, &RecordingSleeper::default())
        .import_example_document_from_filepath(&input)
        .content_type("text/plain")
        .display_name("Member newsletter")
        .extra_body_parameters([("extra", json!(true))])
        .timeout(Duration::ZERO)
        .send()
        .await
        .unwrap_err();

    // The timeout ends the wait after one status request.
    let Error::ExampleDocumentJob {
        job_id,
        job,
        source,
        ..
    } = &err
    else {
        panic!("expected Error::ExampleDocumentJob, got {err:?}")
    };
    assert_eq!(job_id.as_deref(), Some(JOB_ID));
    assert_eq!(
        job.as_ref().and_then(|j| j.status().cloned()),
        Some(ExampleDocumentJobStatus::Processing)
    );
    assert!(
        matches!(**source, Error::Api { status: None, .. }),
        "{source:?}"
    );
    // The cause is the source, not part of the message.
    assert_eq!(err.to_string(), "example document job failed");
    assert!(err.source().is_some());
    assert_eq!(err.status(), None);
    assert!(!err.should_retry());
    let uploads = uploads(&server).await;
    assert_eq!(
        header_value(&uploads[0], "content-type"),
        Some("text/plain")
    );
}

#[tokio::test]
async fn import_from_filepath_wraps_api_errors_with_their_status() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v3/example_documents/import"))
        .respond_with(ResponseTemplate::new(456).set_body_json(json!({"message": "limit"})))
        .mount(&server)
        .await;
    let input = input_file("newsletter.txt", CONTENT);
    let err = client(&server)
        .import_example_document_from_filepath(&input)
        .send()
        .await
        .unwrap_err();
    assert!(
        matches!(&err, Error::ExampleDocumentJob { job_id: None, source, .. }
            if matches!(**source, Error::QuotaExceeded { .. })),
        "{err:?}"
    );
    assert_eq!(err.status(), Some(456));
}

#[tokio::test]
async fn import_from_filepath_input_errors() {
    let server = MockServer::start().await;
    let c = client(&server);

    let missing = temp_path("missing.txt");
    let err = c
        .import_example_document_from_filepath(&missing)
        .send()
        .await
        .unwrap_err();
    assert!(matches!(&err, Error::Argument { .. }), "{err:?}");

    let empty = input_file("empty.txt", b"");
    let err = c
        .import_example_document_from_filepath(&empty)
        .send()
        .await
        .unwrap_err();
    assert!(
        matches!(&err, Error::ExampleDocumentJob { job_id: None, job: None, source, .. }
            if matches!(**source, Error::Argument { .. })),
        "{err:?}"
    );

    let directory = temp_path("dir.txt");
    std::fs::create_dir(&directory).unwrap();
    let err = c
        .import_example_document_from_filepath(&directory)
        .send()
        .await
        .unwrap_err();
    assert!(
        matches!(&err, Error::ExampleDocumentJob { job_id: None, source, .. }
            if matches!(**source, Error::Io { .. })),
        "{err:?}"
    );
    assert!(server.received_requests().await.unwrap().is_empty());
}
