use deepl::DeepL;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

#[tokio::test]
async fn translate_text_round_trip() {
    let server = MockServer::start().await;

    Mock::given(method("POST"))
        .and(path("/v2/translate"))
        .and(header("Authorization", "DeepL-Auth-Key test-key:fx"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "translations": [
                { "detected_source_language": "EN", "text": "Hallo, Welt!" }
            ]
        })))
        .mount(&server)
        .await;

    let client = DeepL::builder("test-key:fx")
        .server_url(server.uri())
        .build();

    let out = client
        .translate_text(["Hello, world!"], "DE")
        .await
        .expect("translation should succeed");

    assert_eq!(out.len(), 1);
    assert_eq!(out[0].text, "Hallo, Welt!");
    assert_eq!(out[0].detected_source_lang, "EN");
}

#[tokio::test]
async fn auth_failure_maps_to_auth_error() {
    let server = MockServer::start().await;

    Mock::given(method("POST"))
        .and(path("/v2/translate"))
        .respond_with(ResponseTemplate::new(403))
        .mount(&server)
        .await;

    let client = DeepL::builder("bad-key").server_url(server.uri()).build();

    let err = client
        .translate_text(["Hello"], "DE")
        .await
        .expect_err("403 should be an error");

    assert!(matches!(err, deepl::Error::Auth));
}
