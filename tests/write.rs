//! Offline tests for rephrase and correct (`/v2/write/*`) against wiremock.

use deepl::{DeepLClient, WriteResult, WritingStyle, WritingTone};
use serde_json::{json, Value};
use wiremock::matchers::{body_json, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn improvement(text: &str) -> Value {
    json!({"text": text, "detected_source_language": "en", "target_language": "en-US"})
}

/// Mount a mock that matches the exact request to `endpoint` and answers with
/// `improvements`, then build a client pointed at it.
async fn expect_write(
    endpoint: &str,
    body: Value,
    improvements: Vec<Value>,
) -> (MockServer, DeepLClient) {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(endpoint))
        .and(header("Authorization", "DeepL-Auth-Key k:fx"))
        .and(header("Content-Type", "application/json"))
        .and(body_json(body))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({ "improvements": improvements })),
        )
        .expect(1)
        .mount(&server)
        .await;
    let client = DeepLClient::builder("k:fx")
        .server_url(server.uri())
        .max_retries(0)
        .build()
        .unwrap();
    (server, client)
}

fn assert_result(result: &WriteResult, text: &str) {
    assert_eq!(result.text, text);
    assert_eq!(result.detected_source_language, "en");
    assert_eq!(result.target_language, "en-US");
}

#[tokio::test]
async fn rephrase_text_sends_one_text_and_returns_one_result() {
    let (_s, client) = expect_write(
        "/v2/write/rephrase",
        json!({"text": ["How are you?"], "target_lang": "EN-US", "writing_style": "business"}),
        vec![improvement("How are you doing today?")],
    )
    .await;
    let out = client
        .rephrase_text("How are you?")
        .target_lang("EN-US")
        .writing_style(WritingStyle::Business)
        .send()
        .await
        .unwrap();
    assert_result(&out, "How are you doing today?");
}

#[tokio::test]
async fn rephrase_texts_returns_one_result_per_text_in_order() {
    let (_s, client) = expect_write(
        "/v2/write/rephrase",
        json!({"text": ["One", "Two"], "tone": "friendly"}),
        vec![improvement("First"), improvement("Second")],
    )
    .await;
    let out = client
        .rephrase_texts(["One", "Two"])
        .tone(WritingTone::Friendly)
        .send()
        .await
        .unwrap();
    assert_eq!(out.len(), 2);
    assert_result(&out[0], "First");
    assert_result(&out[1], "Second");
}

#[tokio::test]
async fn rephrase_sends_writing_style_and_tone_as_set() {
    let (_s, client) = expect_write(
        "/v2/write/rephrase",
        json!({"text": ["Hi"], "writing_style": "casual", "tone": "diplomatic"}),
        vec![improvement("Hello")],
    )
    .await;
    client
        .rephrase_text("Hi")
        .writing_style(WritingStyle::Casual)
        .tone(WritingTone::Diplomatic)
        .send()
        .await
        .expect("setting tone must not clear writing_style");
}

#[tokio::test]
async fn rephrase_enum_options_accept_any_string() {
    let (_s, client) = expect_write(
        "/v2/write/rephrase",
        json!({"text": ["Hi"], "writing_style": "poetic", "tone": "sarcastic"}),
        vec![improvement("Hello")],
    )
    .await;
    client
        .rephrase_text("Hi")
        .writing_style("poetic")
        .tone("sarcastic")
        .send()
        .await
        .expect("unknown option values must be sent as given");
}

#[tokio::test]
async fn rephrase_sends_extra_body_parameters() {
    let (_s, client) = expect_write(
        "/v2/write/rephrase",
        json!({"text": ["Hi"], "writing_style": null, "custom": 1}),
        vec![improvement("Hello")],
    )
    .await;
    client
        .rephrase_text("Hi")
        .writing_style(WritingStyle::Simple)
        .extra_body_parameters([("writing_style", Value::Null), ("custom", json!(1))])
        .send()
        .await
        .unwrap();
}

#[tokio::test]
async fn correct_text_sends_one_text_and_returns_one_result() {
    let (_s, client) = expect_write(
        "/v2/write/correct",
        json!({"text": ["How are yuo?"]}),
        vec![improvement("How are you?")],
    )
    .await;
    let out = client.correct_text("How are yuo?").send().await.unwrap();
    assert_result(&out, "How are you?");
}

#[tokio::test]
async fn correct_texts_sends_target_lang_and_returns_one_result_per_text() {
    let (_s, client) = expect_write(
        "/v2/write/correct",
        json!({"text": ["Teh cat", "a dog"], "target_lang": "EN-US"}),
        vec![improvement("The cat"), improvement("A dog")],
    )
    .await;
    let out = client
        .correct_texts(["Teh cat", "a dog"])
        .target_lang("EN-US")
        .send()
        .await
        .unwrap();
    assert_eq!(out.len(), 2);
    assert_result(&out[0], "The cat");
    assert_result(&out[1], "A dog");
}

#[tokio::test]
async fn correct_sends_extra_body_parameters() {
    let (_s, client) = expect_write(
        "/v2/write/correct",
        json!({"text": ["Hi"], "custom": "x"}),
        vec![improvement("Hi")],
    )
    .await;
    client
        .correct_text("Hi")
        .extra_body_parameters([("custom", json!("x"))])
        .send()
        .await
        .unwrap();
}

fn assert_too_few(result: Result<impl std::fmt::Debug, deepl::Error>) {
    match result {
        Err(deepl::Error::Api {
            status: Some(200),
            message,
            ..
        }) => {
            assert!(message.contains("improvements"), "{message}")
        }
        other => panic!("expected Error::Api for a short response, got {other:?}"),
    }
}

#[tokio::test]
async fn rephrase_texts_fails_on_fewer_results_than_texts() {
    let (_s, client) = expect_write(
        "/v2/write/rephrase",
        json!({"text": ["One", "Two"]}),
        vec![improvement("First")],
    )
    .await;
    assert_too_few(client.rephrase_texts(["One", "Two"]).send().await);
}

#[tokio::test]
async fn rephrase_text_fails_on_an_empty_response() {
    let (_s, client) = expect_write("/v2/write/rephrase", json!({"text": ["One"]}), vec![]).await;
    assert_too_few(client.rephrase_text("One").send().await);
}

#[tokio::test]
async fn correct_texts_fails_on_fewer_results_than_texts() {
    let (_s, client) = expect_write(
        "/v2/write/correct",
        json!({"text": ["One", "Two"]}),
        vec![improvement("First")],
    )
    .await;
    assert_too_few(client.correct_texts(["One", "Two"]).send().await);
}

#[tokio::test]
async fn correct_text_fails_on_an_empty_response() {
    let (_s, client) = expect_write("/v2/write/correct", json!({"text": ["One"]}), vec![]).await;
    assert_too_few(client.correct_text("One").send().await);
}

/// A client whose server fails the test if it receives any request.
async fn no_request_client() -> (MockServer, DeepLClient) {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&server)
        .await;
    let client = DeepLClient::builder("k:fx")
        .server_url(server.uri())
        .max_retries(0)
        .build()
        .unwrap();
    (server, client)
}

fn assert_argument<T: std::fmt::Debug>(result: Result<T, deepl::Error>) {
    assert!(
        matches!(result, Err(deepl::Error::Argument(_))),
        "expected Error::Argument, got {result:?}"
    );
}

#[tokio::test]
async fn rephrase_text_rejects_an_empty_text() {
    let (_s, client) = no_request_client().await;
    assert_argument(client.rephrase_text("").send().await);
}

#[tokio::test]
async fn rephrase_texts_rejects_an_empty_text_in_the_list() {
    let (_s, client) = no_request_client().await;
    assert_argument(client.rephrase_texts(["Hi", ""]).send().await);
}

#[tokio::test]
async fn rephrase_text_rejects_an_empty_target_lang() {
    let (_s, client) = no_request_client().await;
    assert_argument(client.rephrase_text("Hi").target_lang("").send().await);
}

#[tokio::test]
async fn correct_text_rejects_an_empty_text() {
    let (_s, client) = no_request_client().await;
    assert_argument(client.correct_text("").send().await);
}

#[tokio::test]
async fn correct_texts_rejects_an_empty_text_in_the_list() {
    let (_s, client) = no_request_client().await;
    assert_argument(client.correct_texts(["Hi", ""]).send().await);
}

#[tokio::test]
async fn correct_text_rejects_an_empty_target_lang() {
    let (_s, client) = no_request_client().await;
    assert_argument(client.correct_text("Hi").target_lang("").send().await);
}
