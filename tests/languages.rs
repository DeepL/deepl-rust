use deepl::DeepLClient;
use wiremock::matchers::{header, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

#[tokio::test]
async fn source_languages_parse_without_formality_flag() {
    let server = MockServer::start().await;

    Mock::given(method("GET"))
        .and(path("/v2/languages"))
        .and(query_param("type", "source"))
        .and(header("Authorization", "DeepL-Auth-Key k:fx"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!([
            { "language": "EN", "name": "English" },
            { "language": "DE", "name": "German" }
        ])))
        .mount(&server)
        .await;

    let client = DeepLClient::builder("k:fx")
        .server_url(server.uri())
        .build()
        .unwrap();
    let langs = client
        .get_source_languages()
        .await
        .expect("source languages should parse");

    assert_eq!(langs.len(), 2);
    assert_eq!(langs[0].code, "EN");
    assert_eq!(langs[0].name, "English");
    // Absent on source languages -> defaults to false.
    assert!(!langs[0].supports_formality);
}

#[tokio::test]
async fn target_languages_carry_the_formality_flag() {
    let server = MockServer::start().await;

    Mock::given(method("GET"))
        .and(path("/v2/languages"))
        .and(query_param("type", "target"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!([
            { "language": "DE", "name": "German", "supports_formality": true },
            { "language": "EN-GB", "name": "English (British)", "supports_formality": false }
        ])))
        .mount(&server)
        .await;

    let client = DeepLClient::builder("k")
        .server_url(server.uri())
        .build()
        .unwrap();
    let langs = client
        .get_target_languages()
        .await
        .expect("target languages should parse");

    assert!(langs[0].supports_formality);
    assert!(!langs[1].supports_formality);
    assert_eq!(langs[1].code, "EN-GB");
}

#[tokio::test]
async fn usage_groups_subtypes_and_derives_limit_reached() {
    let server = MockServer::start().await;

    Mock::given(method("GET"))
        .and(path("/v2/usage"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "character_count": 1_250_000,
            "character_limit": 1_250_000,
            "document_count": 3,
            "document_limit": 1000
        })))
        .mount(&server)
        .await;

    let client = DeepLClient::builder("k")
        .server_url(server.uri())
        .build()
        .unwrap();
    let usage = client.get_usage().await.expect("usage should parse");

    let character = usage.character.expect("character usage present");
    assert_eq!(character.count, 1_250_000);
    assert!(character.limit_reached());

    let document = usage.document.expect("document usage present");
    assert!(!document.limit_reached());

    // team_document absent from the body -> None.
    assert!(usage.team_document.is_none());
    assert!(usage.any_limit_reached());
}

#[tokio::test]
async fn glossary_language_pairs_are_unwrapped() {
    let server = MockServer::start().await;

    Mock::given(method("GET"))
        .and(path("/v2/glossary-language-pairs"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "supported_languages": [
                { "source_lang": "en", "target_lang": "de" },
                { "source_lang": "de", "target_lang": "en" }
            ]
        })))
        .mount(&server)
        .await;

    let client = DeepLClient::builder("k")
        .server_url(server.uri())
        .build()
        .unwrap();
    let pairs = client
        .get_glossary_language_pairs()
        .await
        .expect("glossary language pairs should parse");

    assert_eq!(pairs.len(), 2);
    assert_eq!(pairs[0].source_lang, "en");
    assert_eq!(pairs[0].target_lang, "de");
}

#[tokio::test]
async fn usage_auth_failure_maps_to_auth_error() {
    let server = MockServer::start().await;

    Mock::given(method("GET"))
        .and(path("/v2/usage"))
        .respond_with(ResponseTemplate::new(403))
        .mount(&server)
        .await;

    let client = DeepLClient::builder("bad")
        .server_url(server.uri())
        .build()
        .unwrap();
    let err = client
        .get_usage()
        .await
        .expect_err("403 should be an error");

    assert!(matches!(
        err,
        deepl::Error::Authorization { status: 403, .. }
    ));
}
