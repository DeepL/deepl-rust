//! Contract tests driven by the shared, language-neutral fixtures in
//! `fixtures/index.json`. Each fixture pins the wire contract: the `seed`
//! helper mounts a mock that *only* matches the fixture's exact request body, so
//! a test passes only if the SDK serializes the documented options to precisely
//! the spec shape — and the typed result proves the response decodes.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use deepl::{DeepL, ModelType, Sleeper, SplitSentences, TagHandling, TagHandlingVersion};
use serde::Deserialize;
use serde_json::Value;
use wiremock::matchers::{body_json, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const INDEX: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/index.json"));

#[derive(Deserialize)]
struct Index {
    fixtures: Vec<Fixture>,
}

#[derive(Deserialize)]
struct Fixture {
    name: String,
    #[serde(default)]
    expect_category: Option<String>,
    request: ReqSpec,
    #[serde(default)]
    response: Option<RespSpec>,
    #[serde(default)]
    responses: Vec<RespSpec>,
}

#[derive(Deserialize)]
struct ReqSpec {
    method: String,
    path: String,
    #[serde(default)]
    query: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    body: Option<Value>,
}

#[derive(Deserialize, Clone)]
struct RespSpec {
    status: u16,
    #[serde(default)]
    headers: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    body: Option<Value>,
}

fn index() -> Index {
    serde_json::from_str(INDEX).expect("fixtures/index.json parses")
}

impl Index {
    fn get(&self, name: &str) -> &Fixture {
        self.fixtures
            .iter()
            .find(|f| f.name == name)
            .unwrap_or_else(|| panic!("fixture {name} not found"))
    }
}

/// A no-op [`Sleeper`] so retrying fixtures (e.g. a 429) never wait in tests.
#[derive(Clone)]
struct NoSleep;
impl Sleeper for NoSleep {
    fn sleep(&self, _dur: Duration) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        Box::pin(async {})
    }
}

/// Mount a single-response fixture as a mock that only matches its exact request
/// (method, path, query, and — when present — body), then build a client.
async fn seed(fx: &Fixture) -> (MockServer, DeepL) {
    let server = MockServer::start().await;
    let resp = fx.response.as_ref().expect("single-response fixture");

    let mut m = Mock::given(method(fx.request.method.as_str())).and(path(fx.request.path.as_str()));
    if let Some(body) = &fx.request.body {
        m = m.and(body_json(body));
    }
    for (k, v) in &fx.request.query {
        m = m.and(query_param(k.as_str(), v.as_str()));
    }

    let mut tmpl = ResponseTemplate::new(resp.status);
    for (k, v) in &resp.headers {
        tmpl = tmpl.insert_header(k.as_str(), v.as_str());
    }
    if let Some(b) = &resp.body {
        tmpl = tmpl.set_body_json(b.clone());
    }
    m.respond_with(tmpl).mount(&server).await;

    let client = DeepL::builder("k:fx")
        .server_url(server.uri())
        .sleeper(Arc::new(NoSleep))
        .build()
        .unwrap();
    (server, client)
}

#[tokio::test]
async fn translate_basic_round_trip() {
    let idx = index();
    let (_s, client) = seed(idx.get("translate_basic")).await;
    let out = client
        .translate_text(["Hello, world!"], "DE")
        .send()
        .await
        .expect("request matches fixture body and response decodes");
    assert_eq!(out[0].text, "Hallo, Welt!");
    assert_eq!(out[0].detected_source_lang, "EN");
}

#[tokio::test]
async fn translate_formality_serializes_to_spec() {
    let idx = index();
    let (_s, client) = seed(idx.get("translate_formality_more")).await;
    client
        .translate_text(["Hello"], "DE")
        .formality(deepl::Formality::More)
        .send()
        .await
        .expect("formality=more must serialize exactly");
}

#[tokio::test]
async fn translate_split_sentences_serializes_to_spec() {
    let idx = index();
    let (_s, client) = seed(idx.get("translate_split_sentences_nonewlines")).await;
    client
        .translate_text(["a\nb"], "DE")
        .split_sentences(SplitSentences::NoNewlines)
        .send()
        .await
        .expect("split_sentences=nonewlines must serialize exactly");
}

#[tokio::test]
async fn translate_preserve_formatting_and_context() {
    let idx = index();
    let (_s, client) = seed(idx.get("translate_preserve_formatting_and_context")).await;
    client
        .translate_text(["Hello"], "DE")
        .preserve_formatting(true)
        .context("greeting")
        .send()
        .await
        .expect("preserve_formatting + context must serialize exactly");
}

#[tokio::test]
async fn translate_glossary_and_style() {
    let idx = index();
    let (_s, client) = seed(idx.get("translate_glossary_and_style")).await;
    client
        .translate_text(["Hello"], "DE")
        .source_lang("EN")
        .glossary_id("def3a26b-3e84-45b3-84ae-0c0aaf3525f7")
        .style_id("7ff9bfd6-cd85-4190-8503-d6215a321519")
        .send()
        .await
        .expect("glossary_id + style_id must serialize exactly");
}

#[tokio::test]
async fn translate_model_type_and_billed_characters() {
    let idx = index();
    let (_s, client) = seed(idx.get("translate_model_type_billed")).await;
    let out = client
        .translate_text(["Hello"], "DE")
        .model_type(ModelType::PreferQualityOptimized)
        .show_billed_characters(true)
        .send()
        .await
        .expect("model_type + show_billed_characters must serialize exactly");
    assert_eq!(out[0].billed_characters, Some(5));
    assert_eq!(out[0].model_type_used, Some(ModelType::QualityOptimized));
}

#[tokio::test]
async fn translate_tag_handling_xml() {
    let idx = index();
    let (_s, client) = seed(idx.get("translate_tag_handling_xml")).await;
    let out = client
        .translate_text(["<p>Hello</p>"], "DE")
        .tag_handling(TagHandling::Xml)
        .outline_detection(false)
        .splitting_tags(["p"])
        .non_splitting_tags(["b"])
        .ignore_tags(["code"])
        .send()
        .await
        .expect("tag_handling option set must serialize exactly");
    assert_eq!(out[0].tag_handling_version, Some(TagHandlingVersion::V2));
}

#[tokio::test]
async fn translate_glossary_ids() {
    let idx = index();
    let (_s, client) = seed(idx.get("translate_glossary_ids")).await;
    client
        .translate_text(["Hello"], "DE")
        .source_lang("EN")
        .glossary_ids([
            "def3a26b-3e84-45b3-84ae-0c0aaf3525f7",
            "a1b2c3d4-0000-0000-0000-000000000000",
        ])
        .send()
        .await
        .expect("glossary_ids must serialize exactly");
}

#[tokio::test]
async fn translate_tag_handling_version() {
    let idx = index();
    let (_s, client) = seed(idx.get("translate_tag_handling_version")).await;
    let out = client
        .translate_text(["<b>Hello</b>"], "DE")
        .tag_handling(TagHandling::Html)
        .tag_handling_version(TagHandlingVersion::V2)
        .send()
        .await
        .expect("tag_handling_version must serialize exactly");
    assert_eq!(out[0].tag_handling_version, Some(TagHandlingVersion::V2));
}

#[tokio::test]
async fn translate_translation_memory() {
    let idx = index();
    let (_s, client) = seed(idx.get("translate_translation_memory")).await;
    client
        .translate_text(["Hello"], "DE")
        .translation_memory_id("a74d88fb-ed2a-4943-a664-a4512398b994")
        .translation_memory_threshold(80)
        .send()
        .await
        .expect("translation memory options must serialize exactly");
}

#[tokio::test]
async fn translate_custom_instructions() {
    let idx = index();
    let (_s, client) = seed(idx.get("translate_custom_instructions")).await;
    client
        .translate_text(["Hello"], "DE")
        .custom_instructions(["Use a friendly, diplomatic tone"])
        .send()
        .await
        .expect("custom_instructions must serialize exactly");
}

#[tokio::test]
async fn read_endpoints_decode_from_fixtures() {
    let idx = index();

    let (_s1, c1) = seed(idx.get("languages_source")).await;
    let src = c1.get_source_languages().await.unwrap();
    assert!(!src[0].supports_formality);

    let (_s2, c2) = seed(idx.get("languages_target")).await;
    let tgt = c2.get_target_languages().await.unwrap();
    assert!(tgt[0].supports_formality);

    let (_s3, c3) = seed(idx.get("usage")).await;
    let usage = c3.get_usage().await.unwrap();
    assert!(usage.character.unwrap().limit_reached());

    let (_s4, c4) = seed(idx.get("glossary_language_pairs")).await;
    let pairs = c4.get_glossary_language_pairs().await.unwrap();
    assert_eq!(pairs.len(), 2);
}

#[tokio::test]
async fn error_fixtures_map_to_expected_categories() {
    let idx = index();
    for name in ["error_auth", "error_too_many_requests", "error_quota"] {
        let fx = idx.get(name);
        let (_s, client) = seed(fx).await;
        let err = client
            .get_usage()
            .await
            .expect_err("error fixture must fail");
        let category = fx.expect_category.as_deref().unwrap();
        let matches = matches!(
            (category, &err),
            ("auth", deepl::Error::Auth)
                | ("too_many_requests", deepl::Error::TooManyRequests)
                | ("quota", deepl::Error::Quota)
        );
        assert!(matches, "{name}: {err:?} did not map to {category}");
    }
}

#[tokio::test]
async fn retry_sequence_recovers() {
    let idx = index();
    let fx = idx.get("retry_429_then_success");
    assert_eq!(fx.responses.len(), 2, "sequence fixture has two responses");
    let first = &fx.responses[0];
    let second = &fx.responses[1];

    let server = MockServer::start().await;
    let mut first_tmpl = ResponseTemplate::new(first.status);
    for (k, v) in &first.headers {
        first_tmpl = first_tmpl.insert_header(k.as_str(), v.as_str());
    }
    Mock::given(method("POST"))
        .and(path("/v2/translate"))
        .respond_with(first_tmpl)
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v2/translate"))
        .respond_with(
            ResponseTemplate::new(second.status).set_body_json(second.body.clone().unwrap()),
        )
        .mount(&server)
        .await;

    let client = DeepL::builder("k")
        .server_url(server.uri())
        .sleeper(Arc::new(NoSleep))
        .build()
        .unwrap();
    let out = client
        .translate_text(["Hello"], "DE")
        .send()
        .await
        .expect("429 then 200 must recover");
    assert_eq!(out[0].text, "Hallo");
}
