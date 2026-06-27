use deepl::{DeepL, Formality};
use wiremock::matchers::{body_partial_json, header, method, path};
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
        .build()
        .unwrap();

    let out = client
        .translate_text(["Hello, world!"], "DE")
        .send()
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

    let client = DeepL::builder("bad-key")
        .server_url(server.uri())
        .build()
        .unwrap();

    let err = client
        .translate_text(["Hello"], "DE")
        .send()
        .await
        .expect_err("403 should be an error");

    assert!(matches!(err, deepl::Error::Auth));
}

#[tokio::test]
async fn formality_option_is_serialized_on_the_wire() {
    let server = MockServer::start().await;

    Mock::given(method("POST"))
        .and(path("/v2/translate"))
        .and(body_partial_json(
            serde_json::json!({ "formality": "more" }),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "translations": [{ "detected_source_language": "EN", "text": "Hallo" }]
        })))
        .mount(&server)
        .await;

    let client = DeepL::builder("k")
        .server_url(server.uri())
        .build()
        .unwrap();
    // Matches (and thus succeeds) only if `formality: "more"` is in the body.
    client
        .translate_text(["Hello"], "DE")
        .formality(Formality::More)
        .send()
        .await
        .expect("formality option should be sent");
}
