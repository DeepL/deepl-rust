//! Offline spoken terms tests: each call against wiremock with the exact
//! outgoing request declared, the parsed response, and the argument errors
//! raised before any request.

use std::future::Future;
use std::pin::Pin;

use deepl::{DeepLClient, Error, SpokenTerms, SpokenTermsEntries};
use serde_json::{json, Value};
use wiremock::matchers::{body_json, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const ID: &str = "def3a26b-3e84-45b3-84ae-0c0aaf3525f7";

fn client(server: &MockServer) -> DeepLClient {
    DeepLClient::builder("k")
        .server_url(server.uri())
        .build()
        .unwrap()
}

fn spoken_terms_json() -> Value {
    json!({
        "spoken_terms_id": ID,
        "name": "Technical Terms",
        "term_lists": [{"lang": "en", "entry_count": 3}, {"lang": "de", "entry_count": 1}],
        "creation_time": "2025-08-03T14:16:18.329Z"
    })
}

fn spoken_terms(id: &str) -> SpokenTerms {
    let mut value = spoken_terms_json();
    value["spoken_terms_id"] = json!(id);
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
async fn create_sends_trimmed_terms_one_per_line_and_parses_the_collection() {
    let (_s, client) = expect(
        "POST",
        "/v3/spoken-terms",
        Some(json!({
            "name": "Technical Terms",
            "term_lists": [
                {"lang": "en", "entries": "DeepL\nAPI\nwebhook"},
                {"lang": "de", "entries": "Schnittstelle"}
            ]
        })),
        201,
        Some(spoken_terms_json()),
    )
    .await;
    let created = client
        .create_spoken_terms(
            "Technical Terms",
            [
                SpokenTermsEntries::new("en", [" DeepL", "API ", "webhook"]),
                SpokenTermsEntries::new("de", ["Schnittstelle"]),
            ],
        )
        .send()
        .await
        .unwrap();
    assert_eq!(created.spoken_terms_id, ID);
    assert_eq!(created.name, "Technical Terms");
    assert_eq!(
        created.creation_time.to_rfc3339(),
        "2025-08-03T14:16:18.329+00:00"
    );
    assert_eq!(created.term_lists.len(), 2);
    assert_eq!(created.term_lists[0].lang, "en");
    assert_eq!(created.term_lists[0].entry_count, 3);
    assert_eq!(created.term_lists[1].lang, "de");
    assert_eq!(created.term_lists[1].entry_count, 1);
}

#[tokio::test]
async fn create_merges_extra_body_parameters() {
    let (_s, client) = expect(
        "POST",
        "/v3/spoken-terms",
        Some(json!({
            "name": "replaced",
            "term_lists": [{"lang": "en", "entries": "DeepL"}],
            "extra": null
        })),
        201,
        Some(spoken_terms_json()),
    )
    .await;
    client
        .create_spoken_terms("n", [SpokenTermsEntries::new("en", ["DeepL"])])
        .extra_body_parameters([("name", json!("replaced")), ("extra", Value::Null)])
        .send()
        .await
        .unwrap();
}

#[tokio::test]
async fn list_parses_the_collections() {
    let (_s, client) = expect(
        "GET",
        "/v3/spoken-terms",
        None,
        200,
        Some(json!({"spoken_terms": [spoken_terms_json()]})),
    )
    .await;
    let all = client.list_spoken_terms().await.unwrap();
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].spoken_terms_id, ID);
    assert_eq!(all[0].term_lists[0].entry_count, 3);
}

#[tokio::test]
async fn get_accepts_the_object_and_encodes_the_id() {
    let (_s, client) = expect(
        "GET",
        "/v3/spoken-terms/a%2Fb%3F%20c",
        None,
        200,
        Some(spoken_terms_json()),
    )
    .await;
    let fetched = client
        .get_spoken_terms(&spoken_terms("a/b? c"))
        .await
        .unwrap();
    assert_eq!(fetched.spoken_terms_id, ID);
}

#[tokio::test]
async fn update_without_options_sends_an_empty_object() {
    let (_s, client) = expect(
        "PATCH",
        &format!("/v3/spoken-terms/{ID}"),
        Some(json!({})),
        200,
        Some(spoken_terms_json()),
    )
    .await;
    client.update_spoken_terms(ID).send().await.unwrap();
}

#[tokio::test]
async fn update_sends_name_and_term_lists() {
    let (_s, client) = expect(
        "PATCH",
        &format!("/v3/spoken-terms/{ID}"),
        Some(json!({
            "name": "Renamed",
            "term_lists": [{"lang": "en", "entries": "authentication\nendpoint"}],
            "x": 1
        })),
        200,
        Some(spoken_terms_json()),
    )
    .await;
    let updated = client
        .update_spoken_terms(&spoken_terms(ID))
        .name("Renamed")
        .term_lists([SpokenTermsEntries::new(
            "en",
            ["authentication", "\tendpoint "],
        )])
        .extra_body_parameters([("x", json!(1))])
        .send()
        .await
        .unwrap();
    assert_eq!(updated.spoken_terms_id, ID);
}

#[tokio::test]
async fn update_sends_only_the_term_lists_set() {
    let (_s, client) = expect(
        "PATCH",
        &format!("/v3/spoken-terms/{ID}"),
        Some(json!({"term_lists": [{"lang": "de", "entries": "Endpunkt"}]})),
        200,
        Some(spoken_terms_json()),
    )
    .await;
    client
        .update_spoken_terms(ID)
        .term_lists([SpokenTermsEntries::new("de", ["Endpunkt"])])
        .send()
        .await
        .unwrap();
}

#[tokio::test]
async fn delete_sends_delete() {
    let (_s, client) = expect("DELETE", &format!("/v3/spoken-terms/{ID}"), None, 204, None).await;
    client.delete_spoken_terms(ID).await.unwrap();
}

#[tokio::test]
async fn get_entries_sends_lang_and_splits_the_terms() {
    let (server, client) = expect(
        "GET",
        &format!("/v3/spoken-terms/{ID}/entries"),
        None,
        200,
        Some(json!({"lang": "en", "entries": "DeepL\nAPI\n\nweb hook\n"})),
    )
    .await;
    let entries = client
        .get_spoken_terms_entries(ID, "en-GB x")
        .await
        .unwrap();
    assert_eq!(query(&server).await.as_deref(), Some("lang=en-GB%20x"));
    assert_eq!(
        entries,
        SpokenTermsEntries::new("en", ["DeepL", "API", "web hook"])
    );
}

#[tokio::test]
async fn get_entries_of_an_empty_list_has_no_terms() {
    let (_s, client) = expect(
        "GET",
        &format!("/v3/spoken-terms/{ID}/entries"),
        None,
        200,
        Some(json!({"lang": "en", "entries": ""})),
    )
    .await;
    let entries = client.get_spoken_terms_entries(ID, "en").await.unwrap();
    assert!(entries.entries.is_empty());
}

#[tokio::test]
async fn replace_list_puts_the_terms_and_parses_the_list() {
    let (_s, client) = expect(
        "PUT",
        &format!("/v3/spoken-terms/{ID}/term-lists"),
        Some(json!({
            "lang": "en",
            "entries": "DeepL\nAPI\nwebhook\nintegration",
            "x": true
        })),
        200,
        Some(json!({"lang": "en", "entry_count": 4})),
    )
    .await;
    let list = client
        .replace_spoken_terms_list(
            ID,
            SpokenTermsEntries::new("en", ["DeepL", "API", "webhook", " integration"]),
        )
        .extra_body_parameters([("x", json!(true))])
        .send()
        .await
        .unwrap();
    assert_eq!(list.lang, "en");
    assert_eq!(list.entry_count, 4);
}

#[tokio::test]
async fn delete_list_sends_lang() {
    let (server, client) = expect(
        "DELETE",
        &format!("/v3/spoken-terms/{ID}/term-lists"),
        None,
        204,
        None,
    )
    .await;
    client
        .delete_spoken_terms_list(&spoken_terms(ID), "de")
        .await
        .unwrap();
    assert_eq!(query(&server).await.as_deref(), Some("lang=de"));
}

type Call<'a> = Pin<Box<dyn Future<Output = Result<(), Error>> + 'a>>;

fn call<'a, T>(f: impl Future<Output = Result<T, Error>> + 'a) -> Call<'a> {
    Box::pin(async move { f.await.map(|_| ()) })
}

#[tokio::test]
async fn invalid_arguments_fail_before_any_request() {
    let server = MockServer::start().await;
    let c = client(&server);
    let no_id = spoken_terms("");
    let ok = || SpokenTermsEntries::new("en", ["DeepL"]);
    let empty_term = || SpokenTermsEntries::new("en", ["DeepL", "  "]);
    let newline = || SpokenTermsEntries::new("en", ["Deep\nL"]);
    let c1 = || SpokenTermsEntries::new("en", ["a\u{85}b"]);
    let line_separator = || SpokenTermsEntries::new("en", ["a\u{2028}b"]);
    let paragraph_separator = || SpokenTermsEntries::new("en", ["a\u{2029}b"]);
    let no_lang = || SpokenTermsEntries::new("", ["DeepL"]);

    let cases: Vec<(&str, Call<'_>)> = vec![
        // create_spoken_terms
        (
            "create: empty term",
            call(c.create_spoken_terms("n", [ok(), empty_term()]).send()),
        ),
        (
            "create: C0 control",
            call(c.create_spoken_terms("n", [newline()]).send()),
        ),
        (
            "create: C1 control",
            call(c.create_spoken_terms("n", [c1()]).send()),
        ),
        (
            "create: U+2028",
            call(c.create_spoken_terms("n", [line_separator()]).send()),
        ),
        (
            "create: U+2029",
            call(c.create_spoken_terms("n", [paragraph_separator()]).send()),
        ),
        (
            "create: empty lang",
            call(c.create_spoken_terms("n", [no_lang()]).send()),
        ),
        // get_spoken_terms
        ("get: empty id", call(c.get_spoken_terms(""))),
        ("get: object without id", call(c.get_spoken_terms(&no_id))),
        // update_spoken_terms
        ("update: empty id", call(c.update_spoken_terms("").send())),
        (
            "update: object without id",
            call(c.update_spoken_terms(&no_id).name("n").send()),
        ),
        (
            "update: empty term",
            call(c.update_spoken_terms(ID).term_lists([empty_term()]).send()),
        ),
        (
            "update: control character",
            call(c.update_spoken_terms(ID).term_lists([newline()]).send()),
        ),
        (
            "update: empty lang",
            call(c.update_spoken_terms(ID).term_lists([no_lang()]).send()),
        ),
        // delete_spoken_terms
        ("delete: empty id", call(c.delete_spoken_terms(""))),
        (
            "delete: object without id",
            call(c.delete_spoken_terms(&no_id)),
        ),
        // get_spoken_terms_entries
        (
            "get entries: empty id",
            call(c.get_spoken_terms_entries("", "en")),
        ),
        (
            "get entries: object without id",
            call(c.get_spoken_terms_entries(&no_id, "en")),
        ),
        (
            "get entries: empty lang",
            call(c.get_spoken_terms_entries(ID, "")),
        ),
        // replace_spoken_terms_list
        (
            "replace: empty id",
            call(c.replace_spoken_terms_list("", ok()).send()),
        ),
        (
            "replace: object without id",
            call(c.replace_spoken_terms_list(&no_id, ok()).send()),
        ),
        (
            "replace: empty term",
            call(c.replace_spoken_terms_list(ID, empty_term()).send()),
        ),
        (
            "replace: control character",
            call(c.replace_spoken_terms_list(ID, c1()).send()),
        ),
        (
            "replace: empty lang",
            call(c.replace_spoken_terms_list(ID, no_lang()).send()),
        ),
        // delete_spoken_terms_list
        (
            "delete list: empty id",
            call(c.delete_spoken_terms_list("", "en")),
        ),
        (
            "delete list: object without id",
            call(c.delete_spoken_terms_list(&no_id, "en")),
        ),
        (
            "delete list: empty lang",
            call(c.delete_spoken_terms_list(ID, "")),
        ),
    ];
    for (label, future) in cases {
        let err = future.await.expect_err(label);
        assert!(matches!(err, Error::Argument { .. }), "{label}: {err:?}");
    }
    assert!(server.received_requests().await.unwrap().is_empty());
}
