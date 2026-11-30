use chrono::{TimeZone, Utc};
use deepl::{DeepLClient, Usage};
use serde_json::{json, Value};
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

/// Answers `GET /v2/usage` with `body`, calls `get_usage` once and checks the
/// request: no query string and no body.
async fn get_usage(body: Value) -> Usage {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v2/usage"))
        .and(header("Authorization", "DeepL-Auth-Key k"))
        .respond_with(ResponseTemplate::new(200).set_body_json(body))
        .expect(1)
        .mount(&server)
        .await;

    let client = DeepLClient::builder("k")
        .server_url(server.uri())
        .build()
        .unwrap();
    let usage = client.get_usage().await.expect("usage should parse");

    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].url.query(), None);
    assert!(requests[0].body.is_empty());
    usage
}

/// The Pro example of `GET /v2/usage` in the API spec.
fn pro_usage() -> Value {
    json!({
        "character_count": 5_947_223,
        "character_limit": 1_000_000_000_000_u64,
        "products": [
            { "product_type": "write", "billing_unit": "characters",
              "api_key_unit_count": 0, "account_unit_count": 5643,
              "api_key_character_count": 0, "character_count": 5643 },
            { "product_type": "speechToText", "billing_unit": "minutes",
              "api_key_unit_count": 30, "account_unit_count": 30,
              "api_key_character_count": 0, "character_count": 0 }
        ],
        "api_key_character_count": 636,
        "api_key_character_limit": 1_000_000_000_000_u64,
        "speech_to_text_milliseconds_count": 0,
        "speech_to_text_milliseconds_limit": 0,
        "speech_to_text_minutes_count": 30,
        "speech_to_text_minutes_limit": 600,
        "speech_to_speech_minutes_count": 12,
        "speech_to_speech_minutes_limit": 600,
        "start_time": "2025-05-13T09:18:42Z",
        "end_time": "2025-06-13T09:18:42Z"
    })
}

#[tokio::test]
async fn get_usage_parses_every_field() {
    let usage = get_usage(pro_usage()).await;

    let character = usage.character.clone().expect("character");
    assert_eq!(
        (character.count, character.limit),
        (5_947_223, 1_000_000_000_000)
    );
    let api_key = usage.api_key_character.clone().expect("api_key_character");
    assert_eq!((api_key.count, api_key.limit), (636, 1_000_000_000_000));
    let stt = usage
        .speech_to_text_minutes
        .clone()
        .expect("speech_to_text_minutes");
    assert_eq!((stt.count, stt.limit), (30, 600));
    let sts = usage
        .speech_to_speech_minutes
        .clone()
        .expect("speech_to_speech_minutes");
    assert_eq!((sts.count, sts.limit), (12, 600));

    let products = usage.products.clone().expect("products");
    assert_eq!(products.len(), 2);
    assert_eq!(products[0].product_type.as_deref(), Some("write"));
    assert_eq!(products[0].billing_unit.as_deref(), Some("characters"));
    assert_eq!(products[0].api_key_unit_count, Some(0));
    assert_eq!(products[0].account_unit_count, Some(5643));
    assert_eq!(products[1].product_type.as_deref(), Some("speechToText"));
    assert_eq!(products[1].billing_unit.as_deref(), Some("minutes"));
    assert_eq!(products[1].api_key_unit_count, Some(30));
    assert_eq!(products[1].account_unit_count, Some(30));

    assert_eq!(
        usage.start_time,
        Some(Utc.with_ymd_and_hms(2025, 5, 13, 9, 18, 42).unwrap())
    );
    assert_eq!(
        usage.end_time,
        Some(Utc.with_ymd_and_hms(2025, 6, 13, 9, 18, 42).unwrap())
    );
    assert!(!usage.any_character_limit_reached());
}

#[tokio::test]
async fn get_usage_leaves_absent_fields_none() {
    // The Free example of `GET /v2/usage` in the API spec.
    let usage =
        get_usage(json!({ "character_count": 180_118, "character_limit": 1_250_000 })).await;

    let character = usage.character.clone().expect("character");
    assert_eq!((character.count, character.limit), (180_118, 1_250_000));
    assert!(!character.limit_reached());
    assert_eq!(usage.api_key_character, None);
    assert_eq!(usage.speech_to_text_minutes, None);
    assert_eq!(usage.speech_to_speech_minutes, None);
    assert_eq!(usage.products, None);
    assert_eq!(usage.start_time, None);
    assert_eq!(usage.end_time, None);
}

#[tokio::test]
async fn get_usage_product_fields_are_optional() {
    let usage = get_usage(json!({ "products": [{}] })).await;

    let product = &usage.products.as_ref().expect("products")[0];
    assert_eq!(product.product_type, None);
    assert_eq!(product.billing_unit, None);
    assert_eq!(product.api_key_unit_count, None);
    assert_eq!(product.account_unit_count, None);
    assert_eq!(usage.character, None);
    assert!(!usage.any_character_limit_reached());
}

#[tokio::test]
async fn get_usage_ignores_document_counts() {
    let usage = get_usage(json!({
        "character_count": 1, "character_limit": 10,
        "document_count": 10, "document_limit": 10,
        "team_document_count": 10, "team_document_limit": 10
    }))
    .await;

    assert!(usage.character.is_some());
    assert!(!usage.any_character_limit_reached());
}

#[tokio::test]
async fn any_character_limit_reached_considers_the_account_characters() {
    let usage = get_usage(json!({
        "character_count": 10, "character_limit": 10,
        "api_key_character_count": 1, "api_key_character_limit": 10
    }))
    .await;

    assert!(usage.character.as_ref().unwrap().limit_reached());
    assert!(usage.any_character_limit_reached());
}

#[tokio::test]
async fn any_character_limit_reached_considers_the_api_key_characters() {
    let usage = get_usage(json!({
        "character_count": 1, "character_limit": 10,
        "api_key_character_count": 11, "api_key_character_limit": 10
    }))
    .await;

    assert!(usage.api_key_character.as_ref().unwrap().limit_reached());
    assert!(usage.any_character_limit_reached());
}

#[tokio::test]
async fn any_character_limit_reached_ignores_speech_minutes() {
    let usage = get_usage(json!({
        "character_count": 1, "character_limit": 10,
        "speech_to_text_minutes_count": 600, "speech_to_text_minutes_limit": 600,
        "speech_to_speech_minutes_count": 600, "speech_to_speech_minutes_limit": 600
    }))
    .await;

    assert!(usage
        .speech_to_text_minutes
        .as_ref()
        .unwrap()
        .limit_reached());
    assert!(usage
        .speech_to_speech_minutes
        .as_ref()
        .unwrap()
        .limit_reached());
    assert!(!usage.any_character_limit_reached());
}

#[tokio::test]
async fn get_usage_reads_an_unparseable_or_missing_time_as_none() {
    let usage = get_usage(json!({
        "character_count": 180_118, "character_limit": 1_250_000,
        "api_key_character_count": 636, "api_key_character_limit": 1_000_000,
        "start_time": "13.05.2025 09:18"
    }))
    .await;

    assert_eq!(usage.start_time, None);
    assert_eq!(usage.end_time, None);
    let character = usage.character.clone().expect("character");
    assert_eq!((character.count, character.limit), (180_118, 1_250_000));
    let api_key = usage.api_key_character.clone().expect("api_key_character");
    assert_eq!((api_key.count, api_key.limit), (636, 1_000_000));
}
