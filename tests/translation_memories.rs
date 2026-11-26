//! Offline translation memory tests: each call against wiremock with the exact
//! outgoing request declared, the parsed response, and the argument errors
//! raised before any request.

use std::future::Future;
use std::pin::Pin;

use chrono::{DateTime, Utc};
use deepl::{
    DeepLClient, Error, TranslationMemoryInfo, TranslationMemoryJob, TranslationMemoryJobStatus,
};
use serde_json::{json, Value};
use wiremock::matchers::{body_json, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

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
        Some(&TranslationMemoryJobStatus::Other("paused".to_string()))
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
    ];
    for (label, future) in cases {
        let err = future.await.expect_err(label);
        assert!(matches!(err, Error::Argument(_)), "{label}: {err:?}");
    }
    assert!(server.received_requests().await.unwrap().is_empty());
}
