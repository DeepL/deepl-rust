//! Offline multilingual glossary tests: each call against wiremock with the
//! exact outgoing request declared, the parsed response, the argument errors
//! raised before any request, and the `GlossaryEntries` TSV conversion.

use std::future::Future;
use std::pin::Pin;

use deepl::{
    DeepLClient, Error, GlossaryEntries, MultilingualGlossaryDictionaryEntries,
    MultilingualGlossaryInfo,
};
use serde_json::{json, Value};
use wiremock::matchers::{body_json, header, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const GID: &str = "def3a26b-3e84-45b3-84ae-0c0aaf3525f7";

fn client(server: &MockServer) -> DeepLClient {
    DeepLClient::builder("k")
        .server_url(server.uri())
        .build()
        .unwrap()
}

fn glossary_json(name: &str) -> Value {
    json!({
        "glossary_id": GID,
        "name": name,
        "dictionaries": [{"source_lang": "en", "target_lang": "de", "entry_count": 2}],
        "creation_time": "2021-08-03T14:16:18.329Z"
    })
}

fn info() -> MultilingualGlossaryInfo {
    serde_json::from_value(glossary_json("My Glossary")).unwrap()
}

fn en_de(entries: impl Into<GlossaryEntries>) -> MultilingualGlossaryDictionaryEntries {
    MultilingualGlossaryDictionaryEntries::new("en", "de", entries)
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

fn tsv_dictionary(entries: &str) -> Value {
    json!({"source_lang": "en", "target_lang": "de", "entries": entries, "entries_format": "tsv"})
}

fn csv_dictionary(entries: &str) -> Value {
    json!({"source_lang": "en", "target_lang": "de", "entries": entries, "entries_format": "csv"})
}

#[tokio::test]
async fn create_sends_tsv_dictionaries_and_parses_the_glossary() {
    let (_s, client) = expect(
        "POST",
        "/v3/glossaries",
        Some(json!({
            "name": "My Glossary",
            "dictionaries": [tsv_dictionary("Hello\tHallo\nGoodbye\tTschüss")]
        })),
        201,
        Some(glossary_json("My Glossary")),
    )
    .await;
    let glossary = client
        .create_multilingual_glossary(
            "My Glossary",
            [en_de([(" Hello ", "Hallo"), ("Goodbye", "\tTschüss")])],
        )
        .send()
        .await
        .unwrap();
    assert_eq!(glossary.glossary_id, GID);
    assert_eq!(glossary.name, "My Glossary");
    assert_eq!(glossary.dictionaries[0].source_lang, "en");
    assert_eq!(glossary.dictionaries[0].target_lang, "de");
    assert_eq!(glossary.dictionaries[0].entry_count, 2);
    assert_eq!(
        glossary.creation_time.to_rfc3339(),
        "2021-08-03T14:16:18.329+00:00"
    );
}

#[tokio::test]
async fn create_merges_extra_body_parameters() {
    let (_s, client) = expect(
        "POST",
        "/v3/glossaries",
        Some(json!({
            "name": "replaced",
            "dictionaries": [tsv_dictionary("a\tb")],
            "extra": null
        })),
        201,
        Some(glossary_json("replaced")),
    )
    .await;
    client
        .create_multilingual_glossary("My Glossary", [en_de([("a", "b")])])
        .extra_body_parameters([("name", json!("replaced")), ("extra", Value::Null)])
        .send()
        .await
        .unwrap();
}

#[tokio::test]
async fn create_from_csv_sends_the_csv_dictionary() {
    let (_s, client) = expect(
        "POST",
        "/v3/glossaries",
        Some(json!({
            "name": "My Glossary",
            "dictionaries": [csv_dictionary("Hello,Hallo\n")],
            "x": 1
        })),
        201,
        Some(glossary_json("My Glossary")),
    )
    .await;
    let glossary = client
        .create_multilingual_glossary_from_csv("My Glossary", "en", "de", "Hello,Hallo\n")
        .extra_body_parameters([("x", json!(1))])
        .send()
        .await
        .unwrap();
    assert_eq!(glossary.glossary_id, GID);
}

#[tokio::test]
async fn list_parses_the_glossaries() {
    let (_s, client) = expect(
        "GET",
        "/v3/glossaries",
        None,
        200,
        Some(json!({"glossaries": [glossary_json("My Glossary")]})),
    )
    .await;
    let glossaries = client.list_multilingual_glossaries().await.unwrap();
    assert_eq!(glossaries.len(), 1);
    assert_eq!(glossaries[0].glossary_id, GID);
    assert_eq!(glossaries[0].dictionaries[0].entry_count, 2);
}

#[tokio::test]
async fn get_accepts_the_glossary_object() {
    let (_s, client) = expect(
        "GET",
        &format!("/v3/glossaries/{GID}"),
        None,
        200,
        Some(glossary_json("My Glossary")),
    )
    .await;
    let glossary = client.get_multilingual_glossary(&info()).await.unwrap();
    assert_eq!(glossary.name, "My Glossary");
}

#[tokio::test]
async fn update_sends_name_and_dictionaries() {
    let (_s, client) = expect(
        "PATCH",
        &format!("/v3/glossaries/{GID}"),
        Some(json!({"name": "New", "dictionaries": [tsv_dictionary("a\tb")]})),
        200,
        Some(glossary_json("New")),
    )
    .await;
    let glossary = client
        .update_multilingual_glossary(GID)
        .name("New")
        .dictionaries([en_de([("a", "b")])])
        .send()
        .await
        .unwrap();
    assert_eq!(glossary.name, "New");
}

#[tokio::test]
async fn update_sends_only_the_dictionaries_set() {
    let (_s, client) = expect(
        "PATCH",
        &format!("/v3/glossaries/{GID}"),
        Some(json!({"dictionaries": [tsv_dictionary("a\tb")]})),
        200,
        Some(glossary_json("My Glossary")),
    )
    .await;
    client
        .update_multilingual_glossary(&info())
        .dictionaries([en_de([("a", "b")])])
        .send()
        .await
        .unwrap();
}

#[tokio::test]
async fn update_without_options_sends_an_empty_object() {
    let (_s, client) = expect(
        "PATCH",
        &format!("/v3/glossaries/{GID}"),
        Some(json!({})),
        200,
        Some(glossary_json("My Glossary")),
    )
    .await;
    client
        .update_multilingual_glossary(GID)
        .send()
        .await
        .unwrap();
}

#[tokio::test]
async fn update_name_patches_the_name() {
    let (_s, client) = expect(
        "PATCH",
        &format!("/v3/glossaries/{GID}"),
        Some(json!({"name": "Renamed", "x": true})),
        200,
        Some(glossary_json("Renamed")),
    )
    .await;
    let glossary = client
        .update_multilingual_glossary_name(GID, "Renamed")
        .extra_body_parameters([("x", json!(true))])
        .send()
        .await
        .unwrap();
    assert_eq!(glossary.name, "Renamed");
}

#[tokio::test]
async fn update_dictionary_patches_one_tsv_dictionary() {
    let (_s, client) = expect(
        "PATCH",
        &format!("/v3/glossaries/{GID}"),
        Some(json!({"dictionaries": [tsv_dictionary("Hello\tHallo")]})),
        200,
        Some(glossary_json("My Glossary")),
    )
    .await;
    client
        .update_multilingual_glossary_dictionary(GID, en_de([("Hello", "Hallo")]))
        .send()
        .await
        .unwrap();
}

#[tokio::test]
async fn update_dictionary_from_csv_patches_one_csv_dictionary() {
    let (_s, client) = expect(
        "PATCH",
        &format!("/v3/glossaries/{GID}"),
        Some(json!({"dictionaries": [csv_dictionary("Hello,Hallo")]})),
        200,
        Some(glossary_json("My Glossary")),
    )
    .await;
    client
        .update_multilingual_glossary_dictionary_from_csv(GID, "en", "de", "Hello,Hallo")
        .send()
        .await
        .unwrap();
}

#[tokio::test]
async fn replace_dictionary_puts_tsv_and_parses_the_dictionary_info() {
    let (_s, client) = expect(
        "PUT",
        &format!("/v3/glossaries/{GID}/dictionaries"),
        Some(tsv_dictionary("Hello\tHallo\nGoodbye\tTschüss")),
        200,
        Some(json!({"source_lang": "en", "target_lang": "de", "entry_count": 2})),
    )
    .await;
    let info = client
        .replace_multilingual_glossary_dictionary(
            GID,
            en_de([("Hello", "Hallo"), ("Goodbye", "Tschüss")]),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(info.source_lang, "en");
    assert_eq!(info.target_lang, "de");
    assert_eq!(info.entry_count, 2);
}

#[tokio::test]
async fn replace_dictionary_from_csv_puts_csv() {
    let mut body = csv_dictionary("Hello,Hallo");
    body["x"] = json!("y");
    let (_s, client) = expect(
        "PUT",
        &format!("/v3/glossaries/{GID}/dictionaries"),
        Some(body),
        200,
        Some(json!({"source_lang": "en", "target_lang": "de", "entry_count": 1})),
    )
    .await;
    let info = client
        .replace_multilingual_glossary_dictionary_from_csv(GID, "en", "de", "Hello,Hallo")
        .extra_body_parameters([("x", json!("y"))])
        .send()
        .await
        .unwrap();
    assert_eq!(info.entry_count, 1);
}

#[tokio::test]
async fn get_dictionary_entries_parses_the_tsv() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(format!("/v3/glossaries/{GID}/entries")))
        .and(query_param("source_lang", "en"))
        .and(query_param("target_lang", "de"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "dictionaries": [tsv_dictionary("Hello\tHallo\nGoodbye\tTschüss")]
        })))
        .expect(1)
        .mount(&server)
        .await;
    let dictionary = client(&server)
        .get_multilingual_glossary_dictionary_entries(&info(), "en", "de")
        .await
        .unwrap();
    assert_eq!(
        dictionary,
        en_de([("Hello", "Hallo"), ("Goodbye", "Tschüss")])
    );
}

#[tokio::test]
async fn get_dictionary_entries_without_a_dictionary_is_not_found() {
    let (_s, client) = expect(
        "GET",
        &format!("/v3/glossaries/{GID}/entries"),
        None,
        200,
        Some(json!({"dictionaries": []})),
    )
    .await;
    let err = client
        .get_multilingual_glossary_dictionary_entries(GID, "en", "de")
        .await
        .unwrap_err();
    assert!(matches!(err, Error::NotFound { .. }), "{err:?}");
}

#[tokio::test]
async fn get_dictionary_entries_that_do_not_parse_are_an_api_error_without_a_status() {
    let (_s, client) = expect(
        "GET",
        &format!("/v3/glossaries/{GID}/entries"),
        None,
        200,
        Some(json!({"dictionaries": [tsv_dictionary("no tab here")]})),
    )
    .await;
    let err = client
        .get_multilingual_glossary_dictionary_entries(GID, "en", "de")
        .await
        .unwrap_err();
    assert!(matches!(err, Error::Api { status: None, .. }), "{err:?}");
}

#[tokio::test]
async fn delete_dictionary_sends_the_language_pair() {
    let server = MockServer::start().await;
    Mock::given(method("DELETE"))
        .and(path(format!("/v3/glossaries/{GID}/dictionaries")))
        .and(query_param("source_lang", "en"))
        .and(query_param("target_lang", "de"))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    client(&server)
        .delete_multilingual_glossary_dictionary(&info(), "en", "de")
        .await
        .unwrap();
}

#[tokio::test]
async fn delete_percent_encodes_the_id() {
    let (_s, client) = expect("DELETE", "/v3/glossaries/a%2Fb%3F%20c", None, 204, None).await;
    client.delete_multilingual_glossary("a/b? c").await.unwrap();
}

type Call<'a> = Pin<Box<dyn Future<Output = Result<(), Error>> + 'a>>;

fn call<'a, T>(f: impl Future<Output = Result<T, Error>> + 'a) -> Call<'a> {
    Box::pin(async move { f.await.map(|_| ()) })
}

#[tokio::test]
async fn invalid_arguments_fail_before_any_request() {
    let server = MockServer::start().await;
    Mock::given(wiremock::matchers::any())
        .respond_with(ResponseTemplate::new(400))
        .expect(0)
        .mount(&server)
        .await;
    let c = client(&server);
    let no_id: MultilingualGlossaryInfo = serde_json::from_value(json!({
        "glossary_id": "", "name": "g", "dictionaries": [],
        "creation_time": "2021-08-03T14:16:18Z"
    }))
    .unwrap();
    let ok = || en_de([("a", "b")]);
    let no_entries = || en_de(GlossaryEntries::new());
    let empty_term = || en_de([("a", "  ")]);
    let control = || en_de([("a\u{7}b", "c")]);
    let c1 = || en_de([("a", "b\u{85}c")]);
    let line_separator = || en_de([("a\u{2028}b", "c")]);
    let no_source = || MultilingualGlossaryDictionaryEntries::new("", "de", [("a", "b")]);
    let no_target = || MultilingualGlossaryDictionaryEntries::new("en", "", [("a", "b")]);

    let cases: Vec<(&str, Call<'_>)> = vec![
        // create_multilingual_glossary
        (
            "create: empty name",
            call(c.create_multilingual_glossary("", [ok()]).send()),
        ),
        (
            "create: no dictionaries",
            call(c.create_multilingual_glossary("g", []).send()),
        ),
        (
            "create: no entries",
            call(c.create_multilingual_glossary("g", [no_entries()]).send()),
        ),
        (
            "create: empty term",
            call(c.create_multilingual_glossary("g", [empty_term()]).send()),
        ),
        (
            "create: C0 control",
            call(c.create_multilingual_glossary("g", [control()]).send()),
        ),
        (
            "create: C1 control",
            call(c.create_multilingual_glossary("g", [c1()]).send()),
        ),
        (
            "create: U+2028",
            call(
                c.create_multilingual_glossary("g", [line_separator()])
                    .send(),
            ),
        ),
        (
            "create: empty source_lang",
            call(c.create_multilingual_glossary("g", [no_source()]).send()),
        ),
        (
            "create: empty target_lang",
            call(c.create_multilingual_glossary("g", [no_target()]).send()),
        ),
        // create_multilingual_glossary_from_csv
        (
            "create csv: empty name",
            call(
                c.create_multilingual_glossary_from_csv("", "en", "de", "a,b")
                    .send(),
            ),
        ),
        (
            "create csv: empty source_lang",
            call(
                c.create_multilingual_glossary_from_csv("g", "", "de", "a,b")
                    .send(),
            ),
        ),
        (
            "create csv: empty target_lang",
            call(
                c.create_multilingual_glossary_from_csv("g", "en", "", "a,b")
                    .send(),
            ),
        ),
        // get_multilingual_glossary
        ("get: empty id", call(c.get_multilingual_glossary(""))),
        (
            "get: object without id",
            call(c.get_multilingual_glossary(&no_id)),
        ),
        // update_multilingual_glossary
        (
            "update: empty id",
            call(c.update_multilingual_glossary("").name("n").send()),
        ),
        (
            "update: object without id",
            call(c.update_multilingual_glossary(&no_id).name("n").send()),
        ),
        (
            "update: empty term",
            call(
                c.update_multilingual_glossary(GID)
                    .dictionaries([empty_term()])
                    .send(),
            ),
        ),
        (
            "update: control term",
            call(
                c.update_multilingual_glossary(GID)
                    .dictionaries([control()])
                    .send(),
            ),
        ),
        (
            "update: empty source_lang",
            call(
                c.update_multilingual_glossary(GID)
                    .dictionaries([no_source()])
                    .send(),
            ),
        ),
        (
            "update: empty target_lang",
            call(
                c.update_multilingual_glossary(GID)
                    .dictionaries([no_target()])
                    .send(),
            ),
        ),
        // update_multilingual_glossary_name
        (
            "update name: empty id",
            call(c.update_multilingual_glossary_name("", "n").send()),
        ),
        (
            "update name: object without id",
            call(c.update_multilingual_glossary_name(&no_id, "n").send()),
        ),
        (
            "update name: empty name",
            call(c.update_multilingual_glossary_name(GID, "").send()),
        ),
        // update_multilingual_glossary_dictionary
        (
            "update dict: empty id",
            call(c.update_multilingual_glossary_dictionary("", ok()).send()),
        ),
        (
            "update dict: object without id",
            call(
                c.update_multilingual_glossary_dictionary(&no_id, ok())
                    .send(),
            ),
        ),
        (
            "update dict: no entries",
            call(
                c.update_multilingual_glossary_dictionary(GID, no_entries())
                    .send(),
            ),
        ),
        (
            "update dict: empty term",
            call(
                c.update_multilingual_glossary_dictionary(GID, empty_term())
                    .send(),
            ),
        ),
        (
            "update dict: control term",
            call(
                c.update_multilingual_glossary_dictionary(GID, control())
                    .send(),
            ),
        ),
        (
            "update dict: empty source_lang",
            call(
                c.update_multilingual_glossary_dictionary(GID, no_source())
                    .send(),
            ),
        ),
        (
            "update dict: empty target_lang",
            call(
                c.update_multilingual_glossary_dictionary(GID, no_target())
                    .send(),
            ),
        ),
        // update_multilingual_glossary_dictionary_from_csv
        (
            "update csv: empty id",
            call(
                c.update_multilingual_glossary_dictionary_from_csv("", "en", "de", "a,b")
                    .send(),
            ),
        ),
        (
            "update csv: object without id",
            call(
                c.update_multilingual_glossary_dictionary_from_csv(&no_id, "en", "de", "a,b")
                    .send(),
            ),
        ),
        (
            "update csv: empty csv",
            call(
                c.update_multilingual_glossary_dictionary_from_csv(GID, "en", "de", "")
                    .send(),
            ),
        ),
        (
            "update csv: empty source_lang",
            call(
                c.update_multilingual_glossary_dictionary_from_csv(GID, "", "de", "a,b")
                    .send(),
            ),
        ),
        (
            "update csv: empty target_lang",
            call(
                c.update_multilingual_glossary_dictionary_from_csv(GID, "en", "", "a,b")
                    .send(),
            ),
        ),
        // replace_multilingual_glossary_dictionary
        (
            "replace: empty id",
            call(c.replace_multilingual_glossary_dictionary("", ok()).send()),
        ),
        (
            "replace: object without id",
            call(
                c.replace_multilingual_glossary_dictionary(&no_id, ok())
                    .send(),
            ),
        ),
        (
            "replace: no entries",
            call(
                c.replace_multilingual_glossary_dictionary(GID, no_entries())
                    .send(),
            ),
        ),
        (
            "replace: empty term",
            call(
                c.replace_multilingual_glossary_dictionary(GID, empty_term())
                    .send(),
            ),
        ),
        (
            "replace: control term",
            call(
                c.replace_multilingual_glossary_dictionary(GID, control())
                    .send(),
            ),
        ),
        (
            "replace: empty source_lang",
            call(
                c.replace_multilingual_glossary_dictionary(GID, no_source())
                    .send(),
            ),
        ),
        (
            "replace: empty target_lang",
            call(
                c.replace_multilingual_glossary_dictionary(GID, no_target())
                    .send(),
            ),
        ),
        // replace_multilingual_glossary_dictionary_from_csv
        (
            "replace csv: empty id",
            call(
                c.replace_multilingual_glossary_dictionary_from_csv("", "en", "de", "a,b")
                    .send(),
            ),
        ),
        (
            "replace csv: object without id",
            call(
                c.replace_multilingual_glossary_dictionary_from_csv(&no_id, "en", "de", "a,b")
                    .send(),
            ),
        ),
        (
            "replace csv: empty csv",
            call(
                c.replace_multilingual_glossary_dictionary_from_csv(GID, "en", "de", "")
                    .send(),
            ),
        ),
        (
            "replace csv: empty source_lang",
            call(
                c.replace_multilingual_glossary_dictionary_from_csv(GID, "", "de", "a,b")
                    .send(),
            ),
        ),
        (
            "replace csv: empty target_lang",
            call(
                c.replace_multilingual_glossary_dictionary_from_csv(GID, "en", "", "a,b")
                    .send(),
            ),
        ),
        // get_multilingual_glossary_dictionary_entries
        (
            "entries: empty id",
            call(c.get_multilingual_glossary_dictionary_entries("", "en", "de")),
        ),
        (
            "entries: object without id",
            call(c.get_multilingual_glossary_dictionary_entries(&no_id, "en", "de")),
        ),
        (
            "entries: empty source_lang",
            call(c.get_multilingual_glossary_dictionary_entries(GID, "", "de")),
        ),
        (
            "entries: empty target_lang",
            call(c.get_multilingual_glossary_dictionary_entries(GID, "en", "")),
        ),
        // delete_multilingual_glossary_dictionary
        (
            "delete dict: empty id",
            call(c.delete_multilingual_glossary_dictionary("", "en", "de")),
        ),
        (
            "delete dict: object without id",
            call(c.delete_multilingual_glossary_dictionary(&no_id, "en", "de")),
        ),
        (
            "delete dict: empty source_lang",
            call(c.delete_multilingual_glossary_dictionary(GID, "", "de")),
        ),
        (
            "delete dict: empty target_lang",
            call(c.delete_multilingual_glossary_dictionary(GID, "en", "")),
        ),
        // delete_multilingual_glossary
        ("delete: empty id", call(c.delete_multilingual_glossary(""))),
        (
            "delete: object without id",
            call(c.delete_multilingual_glossary(&no_id)),
        ),
    ];
    for (label, future) in cases {
        let err = future.await.expect_err(label);
        assert!(matches!(err, Error::Argument { .. }), "{label}: {err:?}");
    }
}

#[test]
fn from_tsv_parses_lines_and_skips_empty_ones() {
    let entries = GlossaryEntries::from_tsv("a\tb\r\n\nc\td\re\tf\n").unwrap();
    assert_eq!(
        entries.iter().collect::<Vec<_>>(),
        [("a", "b"), ("c", "d"), ("e", "f")]
    );
    assert_eq!(entries.get("c"), Some("d"));
    assert_eq!(entries.len(), 3);
}

#[test]
fn from_tsv_rejects_malformed_lines_and_duplicate_terms() {
    for tsv in ["a b", "a\tb\tc", "a\tb\na\tc"] {
        let err = GlossaryEntries::from_tsv(tsv).unwrap_err();
        assert!(matches!(err, Error::Argument { .. }), "{tsv:?}: {err:?}");
    }
}

#[test]
fn to_tsv_trims_terms_and_keeps_insertion_order() {
    let mut entries = GlossaryEntries::from([("  b ", " 2"), ("a", "1")]);
    assert_eq!(entries.insert("a", "3"), Some("1".to_string()));
    assert_eq!(entries.to_tsv().unwrap(), "b\t2\na\t3");
}
