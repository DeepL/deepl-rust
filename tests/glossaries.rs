//! Multilingual (v3) glossary contract tests: each CRUD + entries call exercised
//! over the real HTTP path against wiremock, driven by the shared fixtures. A
//! mock matches a fixture's exact method/path/query/body, so a test passes only
//! if the SDK serializes the documented request precisely and decodes the typed
//! response.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use deepl::{DeepL, EntriesFormat, GlossaryDictionary, Sleeper};
use serde_json::Value;
use wiremock::matchers::{body_json, method, path, query_param};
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

/// Mount a mock matching a fixture's exact request (method, path, query, and —
/// when present — JSON body) and replying with its status + optional body, then
/// build a client pointed at it.
async fn seed(fx: &Value) -> (MockServer, DeepL) {
    let server = MockServer::start().await;
    let req = &fx["request"];
    let resp = &fx["response"];

    let mut m = Mock::given(method(req["method"].as_str().unwrap()))
        .and(path(req["path"].as_str().unwrap()));
    if let Some(body) = req.get("body") {
        if !body.is_null() {
            m = m.and(body_json(body.clone()));
        }
    }
    if let Some(query) = req.get("query").and_then(|q| q.as_object()) {
        for (k, v) in query {
            m = m.and(query_param(k.as_str(), v.as_str().unwrap()));
        }
    }

    let mut tmpl = ResponseTemplate::new(resp["status"].as_u64().unwrap() as u16);
    if let Some(body) = resp.get("body") {
        if !body.is_null() {
            tmpl = tmpl.set_body_json(body.clone());
        }
    }
    m.respond_with(tmpl).mount(&server).await;

    let client = DeepL::builder("k:fx")
        .server_url(server.uri())
        .sleeper(Arc::new(NoSleep))
        .build()
        .unwrap();
    (server, client)
}

const GID: &str = "def3a26b-3e84-45b3-84ae-0c0aaf3525f7";

fn en_de_dictionary(entries: &str) -> GlossaryDictionary {
    GlossaryDictionary {
        source_lang: "en".to_string(),
        target_lang: "de".to_string(),
        entries: entries.to_string(),
        entries_format: EntriesFormat::Tsv,
    }
}

#[tokio::test]
async fn create_glossary_serializes_and_decodes() {
    let idx = fixtures();
    let (_s, client) = seed(&fixture(&idx, "glossary_create")).await;
    let glossary = client
        .create_glossary("My Glossary", vec![en_de_dictionary("Hello\tGuten Tag")])
        .await
        .expect("create body must serialize exactly and the response decode");
    assert_eq!(glossary.glossary_id, GID);
    assert_eq!(glossary.name, "My Glossary");
    assert_eq!(glossary.dictionaries.len(), 1);
    assert_eq!(glossary.dictionaries[0].source_lang, "en");
    assert_eq!(glossary.dictionaries[0].entry_count, 1);
    assert_eq!(glossary.creation_time, "2021-08-03T14:16:18.329Z");
}

#[tokio::test]
async fn list_glossaries_decodes_envelope() {
    let idx = fixtures();
    let (_s, client) = seed(&fixture(&idx, "glossary_list")).await;
    let glossaries = client.list_glossaries().await.expect("list must decode");
    assert_eq!(glossaries.len(), 1);
    assert_eq!(glossaries[0].glossary_id, GID);
}

#[tokio::test]
async fn get_glossary_decodes() {
    let idx = fixtures();
    let (_s, client) = seed(&fixture(&idx, "glossary_get")).await;
    let glossary = client.get_glossary(GID).await.expect("get must decode");
    assert_eq!(glossary.name, "My Glossary");
}

#[tokio::test]
async fn rename_glossary_patches_and_decodes() {
    let idx = fixtures();
    let (_s, client) = seed(&fixture(&idx, "glossary_rename")).await;
    let glossary = client
        .rename_glossary(GID, "Renamed Glossary")
        .await
        .expect("rename PATCH body must serialize exactly");
    assert_eq!(glossary.name, "Renamed Glossary");
}

#[tokio::test]
async fn get_glossary_entries_returns_the_dictionary() {
    let idx = fixtures();
    let (_s, client) = seed(&fixture(&idx, "glossary_get_entries")).await;
    let dictionary = client
        .get_glossary_entries(GID, "en", "de")
        .await
        .expect("entries query must match and the wrapped dictionary decode");
    assert_eq!(dictionary.source_lang, "en");
    assert_eq!(dictionary.target_lang, "de");
    assert_eq!(dictionary.entries, "Hello\tGuten Tag");
    assert_eq!(dictionary.entries_format, EntriesFormat::Tsv);
}

#[tokio::test]
async fn replace_glossary_dictionary_puts_and_decodes() {
    let idx = fixtures();
    let (_s, client) = seed(&fixture(&idx, "glossary_replace_dictionary")).await;
    let info = client
        .replace_glossary_dictionary(GID, en_de_dictionary("Hello\tGuten Tag\nGoodbye\tTschüss"))
        .await
        .expect("PUT dictionary body must serialize exactly");
    assert_eq!(info.source_lang, "en");
    assert_eq!(info.target_lang, "de");
    assert_eq!(info.entry_count, 2);
}

#[tokio::test]
async fn delete_glossary_dictionary_sends_query_and_succeeds() {
    let idx = fixtures();
    let (_s, client) = seed(&fixture(&idx, "glossary_delete_dictionary")).await;
    client
        .delete_glossary_dictionary(GID, "en", "de")
        .await
        .expect("DELETE with the language-pair query must succeed on 204");
}

#[tokio::test]
async fn delete_glossary_succeeds_on_204() {
    let idx = fixtures();
    let (_s, client) = seed(&fixture(&idx, "glossary_delete")).await;
    client
        .delete_glossary(GID)
        .await
        .expect("DELETE must succeed on a 204 with no body");
}

#[test]
fn entries_format_serializes_to_wire_values() {
    assert_eq!(
        serde_json::to_value(EntriesFormat::Tsv).unwrap(),
        Value::String("tsv".to_string())
    );
    assert_eq!(
        serde_json::to_value(EntriesFormat::Csv).unwrap(),
        Value::String("csv".to_string())
    );
}
