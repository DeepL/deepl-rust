//! Offline style profile tests: each call against wiremock with the exact
//! outgoing request declared, the parsed response, and the argument errors
//! raised before any request.

use std::future::Future;
use std::pin::Pin;

use deepl::{
    DeepLClient, Error, MultilingualGlossaryInfo, MultilingualGlossaryRef, StyleProfile,
    StyleRuleInfo, StyleRuleRef, TranslationMemoryInfo, TranslationMemoryRef,
};
use serde_json::{json, Value};
use wiremock::matchers::{body_json, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const PID: &str = "3f1c9d0e-7a24-4b58-9c31-8f0e5d2a1b47";
const GID: &str = "4d0a2e1c-6b93-4f7a-8d15-2c6e9a3b7f81";
const SID: &str = "bd0a38f3-1831-440b-a8dd-2c702e2325ab";
const TID: &str = "a74d88fb-ed2a-4943-a664-a4512398b994";

fn client(server: &MockServer) -> DeepLClient {
    DeepLClient::builder("k")
        .server_url(server.uri())
        .build()
        .unwrap()
}

/// A style profile with every field set.
fn full_json() -> Value {
    json!({
        "style_profile_id": PID,
        "name": "Legal, German",
        "description": "Contract wording",
        "industry": "Legal",
        "glossary_ids": [GID],
        "style_rule_ids": [SID],
        "translation_memory_ids": [TID],
        "glossary_priority_order_enabled": true,
        "creation_time": "2026-04-01T16:34:25.223Z",
        "updated_time": "2026-08-06T09:12:44.108Z"
    })
}

/// A style profile without the optional `description` and `industry`.
fn minimal_json() -> Value {
    json!({
        "style_profile_id": PID,
        "name": "Marketing",
        "glossary_ids": [],
        "style_rule_ids": [],
        "translation_memory_ids": [],
        "glossary_priority_order_enabled": false,
        "creation_time": "2026-07-14T11:02:09.640Z",
        "updated_time": "2026-07-14T11:02:09.640Z"
    })
}

fn profile(id: &str) -> StyleProfile {
    let mut value = minimal_json();
    value["style_profile_id"] = json!(id);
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
async fn list_without_options_sends_no_query_and_parses_every_field() {
    let (server, client) = expect(
        "GET",
        "/v3/style_profiles",
        None,
        200,
        Some(json!({"style_profiles": [full_json(), minimal_json()], "total_count": 2})),
    )
    .await;
    let profiles = client.list_style_profiles().send().await.unwrap();
    assert_eq!(query(&server).await, None);
    assert_eq!(profiles.len(), 2);
    let full = &profiles[0];
    assert_eq!(full.style_profile_id, PID);
    assert_eq!(full.name, "Legal, German");
    assert_eq!(full.description.as_deref(), Some("Contract wording"));
    assert_eq!(full.industry.as_deref(), Some("Legal"));
    assert_eq!(full.glossary_ids, [GID]);
    assert_eq!(full.style_rule_ids, [SID]);
    assert_eq!(full.translation_memory_ids, [TID]);
    assert!(full.glossary_priority_order_enabled);
    assert_eq!(
        full.creation_time.to_rfc3339(),
        "2026-04-01T16:34:25.223+00:00"
    );
    assert_eq!(
        full.updated_time.to_rfc3339(),
        "2026-08-06T09:12:44.108+00:00"
    );
    let minimal = &profiles[1];
    assert_eq!(minimal.description, None);
    assert_eq!(minimal.industry, None);
    assert!(minimal.glossary_ids.is_empty());
    assert!(!minimal.glossary_priority_order_enabled);
}

#[tokio::test]
async fn list_sends_page_and_page_size() {
    let (server, client) = expect(
        "GET",
        "/v3/style_profiles",
        None,
        200,
        Some(json!({"style_profiles": []})),
    )
    .await;
    let profiles = client
        .list_style_profiles()
        .page(2)
        .page_size(25)
        .send()
        .await
        .unwrap();
    assert_eq!(query(&server).await.as_deref(), Some("page=2&page_size=25"));
    assert!(profiles.is_empty());
}

#[tokio::test]
async fn create_without_options_sends_the_name_only() {
    let (_s, client) = expect(
        "POST",
        "/v3/style_profiles",
        Some(json!({"name": "Marketing"})),
        201,
        Some(minimal_json()),
    )
    .await;
    let profile = client
        .create_style_profile("Marketing")
        .send()
        .await
        .unwrap();
    assert_eq!(profile.style_profile_id, PID);
    assert_eq!(profile.description, None);
}

#[tokio::test]
async fn create_sends_every_option_and_extra_parameters() {
    let (_s, client) = expect(
        "POST",
        "/v3/style_profiles",
        Some(json!({
            "name": "Legal, German",
            "description": "Contract wording",
            "industry": "Legal",
            "glossary_ids": [GID, "g2"],
            "style_rule_ids": [SID, "s2"],
            "translation_memory_ids": [TID, "t2"],
            "glossary_priority_order_enabled": true,
            "extra": null
        })),
        201,
        Some(full_json()),
    )
    .await;
    let glossary: MultilingualGlossaryInfo = serde_json::from_value(json!({
        "glossary_id": "g2", "name": "g", "dictionaries": [],
        "creation_time": "2026-04-01T16:34:25.223Z"
    }))
    .unwrap();
    let style_rule: StyleRuleInfo = serde_json::from_value(json!({
        "style_id": "s2", "name": "r", "language": "en", "version": 1,
        "creation_time": "2026-04-01T16:34:25.223Z", "updated_time": "2026-04-01T16:34:25.223Z"
    }))
    .unwrap();
    let memory: TranslationMemoryInfo = serde_json::from_value(json!({
        "translation_memory_id": "t2", "name": "m", "source_language": "en",
        "target_languages": ["de"], "segment_count": 1
    }))
    .unwrap();
    let profile = client
        .create_style_profile("Legal, German")
        .description("Contract wording")
        .industry("Legal")
        .glossary_ids([MultilingualGlossaryRef::from(GID), (&glossary).into()])
        .style_rule_ids([StyleRuleRef::from(SID), (&style_rule).into()])
        .translation_memory_ids([TranslationMemoryRef::from(TID), (&memory).into()])
        .glossary_priority_order_enabled(true)
        .extra_body_parameters([("extra", Value::Null)])
        .send()
        .await
        .unwrap();
    assert_eq!(profile.name, "Legal, German");
}

#[tokio::test]
async fn get_accepts_the_style_profile_object_and_encodes_the_id() {
    let (_s, client) = expect(
        "GET",
        "/v3/style_profiles/a%2Fb%3F%20c",
        None,
        200,
        Some(full_json()),
    )
    .await;
    let profile = client.get_style_profile(&profile("a/b? c")).await.unwrap();
    assert_eq!(profile.style_profile_id, PID);
}

#[tokio::test]
async fn update_without_options_sends_an_empty_object() {
    let (_s, client) = expect(
        "PATCH",
        &format!("/v3/style_profiles/{PID}"),
        Some(json!({})),
        200,
        Some(minimal_json()),
    )
    .await;
    client.update_style_profile(PID).send().await.unwrap();
}

#[tokio::test]
async fn update_sends_the_fields_set_as_given() {
    let (_s, client) = expect(
        "PATCH",
        &format!("/v3/style_profiles/{PID}"),
        Some(json!({
            "name": "Renamed",
            "description": "",
            "industry": "",
            "glossary_ids": [],
            "style_rule_ids": [SID],
            "translation_memory_ids": [""],
            "glossary_priority_order_enabled": false,
            "x": 1
        })),
        200,
        Some(full_json()),
    )
    .await;
    let profile = client
        .update_style_profile(&profile(PID))
        .name("Renamed")
        .description("")
        .industry("")
        .glossary_ids(Vec::<&str>::new())
        .style_rule_ids([SID])
        .translation_memory_ids([""])
        .glossary_priority_order_enabled(false)
        .extra_body_parameters([("x", json!(1))])
        .send()
        .await
        .unwrap();
    assert_eq!(profile.style_profile_id, PID);
}

#[tokio::test]
async fn delete_sends_delete() {
    let (_s, client) = expect(
        "DELETE",
        &format!("/v3/style_profiles/{PID}"),
        None,
        204,
        None,
    )
    .await;
    client.delete_style_profile(PID).await.unwrap();
}

type Call<'a> = Pin<Box<dyn Future<Output = Result<(), Error>> + 'a>>;

fn call<'a, T>(future: impl Future<Output = Result<T, Error>> + 'a) -> Call<'a> {
    Box::pin(async move { future.await.map(|_| ()) })
}

#[tokio::test]
async fn empty_style_profile_ids_are_argument_errors_without_a_request() {
    let server = MockServer::start().await;
    let c = client(&server);
    let no_id = profile("");
    let cases: Vec<(&str, Call<'_>)> = vec![
        ("get: empty id", call(c.get_style_profile(""))),
        ("get: object without id", call(c.get_style_profile(&no_id))),
        ("update: empty id", call(c.update_style_profile("").send())),
        (
            "update: object without id",
            call(c.update_style_profile(&no_id).name("n").send()),
        ),
        ("delete: empty id", call(c.delete_style_profile(""))),
        (
            "delete: object without id",
            call(c.delete_style_profile(&no_id)),
        ),
    ];
    for (label, future) in cases {
        let err = future.await.expect_err(label);
        assert!(matches!(err, Error::Argument { .. }), "{label}: {err:?}");
    }
    assert!(server.received_requests().await.unwrap().is_empty());
}
