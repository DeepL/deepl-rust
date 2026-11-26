use deepl::{
    DeepLClient, Formality, ModelType, SentenceSplittingMode, TagHandlingMode, TagHandlingVersion,
};
use wiremock::matchers::{body_json, body_partial_json, header, method, path};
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

    let client = DeepLClient::builder("test-key:fx")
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

    let client = DeepLClient::builder("bad-key")
        .server_url(server.uri())
        .build()
        .unwrap();

    let err = client
        .translate_text(["Hello"], "DE")
        .send()
        .await
        .expect_err("403 should be an error");

    assert!(matches!(
        err,
        deepl::Error::Authorization { status: 403, .. }
    ));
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

    let client = DeepLClient::builder("k")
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

/// Mount a mock that answers `response` only to a translate request with
/// exactly `body`.
async fn expect_translate(
    body: serde_json::Value,
    response: serde_json::Value,
) -> (MockServer, DeepLClient) {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v2/translate"))
        .and(body_json(body))
        .respond_with(ResponseTemplate::new(200).set_body_json(response))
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

#[tokio::test]
async fn translate_basic_round_trip() {
    let (_s, client) = expect_translate(
        serde_json::json!({"text": ["Hello, world!"], "target_lang": "DE"}),
        serde_json::json!({"translations": [{"detected_source_language": "EN", "text": "Hallo, Welt!"}]}),
    )
    .await;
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
    let (_s, client) = expect_translate(
        serde_json::json!({"text": ["Hello"], "target_lang": "DE", "formality": "more"}),
        serde_json::json!({"translations": [{"detected_source_language": "EN", "text": "Guten Tag"}]}),
    )
    .await;
    client
        .translate_text(["Hello"], "DE")
        .formality(deepl::Formality::More)
        .send()
        .await
        .expect("formality=more must serialize exactly");
}

#[tokio::test]
async fn translate_split_sentences_serializes_to_spec() {
    let (_s, client) = expect_translate(
        serde_json::json!({"text": ["a
b"], "target_lang": "DE", "split_sentences": "nonewlines"}),
        serde_json::json!({"translations": [{"detected_source_language": "EN", "text": "a
b"}]}),
    )
    .await;
    client
        .translate_text(["a\nb"], "DE")
        .split_sentences(SentenceSplittingMode::NoNewlines)
        .send()
        .await
        .expect("split_sentences=nonewlines must serialize exactly");
}

#[tokio::test]
async fn translate_preserve_formatting_and_context() {
    let (_s, client) = expect_translate(
        serde_json::json!({"text": ["Hello"], "target_lang": "DE", "preserve_formatting": true, "context": "greeting"}),
        serde_json::json!({"translations": [{"detected_source_language": "EN", "text": "Hallo"}]}),
    )
    .await;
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
    let (_s, client) = expect_translate(
        serde_json::json!({"text": ["Hello"], "target_lang": "DE", "source_lang": "EN", "glossary_id": "def3a26b-3e84-45b3-84ae-0c0aaf3525f7", "style_id": "7ff9bfd6-cd85-4190-8503-d6215a321519"}),
        serde_json::json!({"translations": [{"detected_source_language": "EN", "text": "Hallo"}]}),
    )
    .await;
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
    let (_s, client) = expect_translate(
        serde_json::json!({"text": ["Hello"], "target_lang": "DE", "model_type": "prefer_quality_optimized", "show_billed_characters": true}),
        serde_json::json!({"translations": [{"detected_source_language": "EN", "text": "Hallo", "billed_characters": 5, "model_type_used": "quality_optimized"}]}),
    )
    .await;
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
    let (_s, client) = expect_translate(
        serde_json::json!({"text": ["<p>Hello</p>"], "target_lang": "DE", "tag_handling": "xml", "outline_detection": false, "splitting_tags": ["p"], "non_splitting_tags": ["b"], "ignore_tags": ["code"]}),
        serde_json::json!({"translations": [{"detected_source_language": "EN", "text": "<p>Hallo</p>", "tag_handling_version": "v2"}]}),
    )
    .await;
    let out = client
        .translate_text(["<p>Hello</p>"], "DE")
        .tag_handling(TagHandlingMode::Xml)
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
    let (_s, client) = expect_translate(
        serde_json::json!({"text": ["Hello"], "target_lang": "DE", "source_lang": "EN", "glossary_ids": ["def3a26b-3e84-45b3-84ae-0c0aaf3525f7", "a1b2c3d4-0000-0000-0000-000000000000"]}),
        serde_json::json!({"translations": [{"detected_source_language": "EN", "text": "Hallo"}]}),
    )
    .await;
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
    let (_s, client) = expect_translate(
        serde_json::json!({"text": ["<b>Hello</b>"], "target_lang": "DE", "tag_handling": "html", "tag_handling_version": "v2"}),
        serde_json::json!({"translations": [{"detected_source_language": "EN", "text": "<b>Hallo</b>", "tag_handling_version": "v2"}]}),
    )
    .await;
    let out = client
        .translate_text(["<b>Hello</b>"], "DE")
        .tag_handling(TagHandlingMode::Html)
        .tag_handling_version(TagHandlingVersion::V2)
        .send()
        .await
        .expect("tag_handling_version must serialize exactly");
    assert_eq!(out[0].tag_handling_version, Some(TagHandlingVersion::V2));
}

#[tokio::test]
async fn translate_translation_memory() {
    let (_s, client) = expect_translate(
        serde_json::json!({"text": ["Hello"], "target_lang": "DE", "translation_memory_id": "a74d88fb-ed2a-4943-a664-a4512398b994", "translation_memory_threshold": 80}),
        serde_json::json!({"translations": [{"detected_source_language": "EN", "text": "Hallo"}]}),
    )
    .await;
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
    let (_s, client) = expect_translate(
        serde_json::json!({"text": ["Hello"], "target_lang": "DE", "custom_instructions": ["Use a friendly, diplomatic tone"]}),
        serde_json::json!({"translations": [{"detected_source_language": "EN", "text": "Hallo"}]}),
    )
    .await;
    client
        .translate_text(["Hello"], "DE")
        .custom_instructions(["Use a friendly, diplomatic tone"])
        .send()
        .await
        .expect("custom_instructions must serialize exactly");
}

#[tokio::test]
async fn translate_enum_options_accept_any_string() {
    let (_s, client) = expect_translate(
        serde_json::json!({"text": ["Hello"], "target_lang": "DE", "formality": "very_formal", "model_type": "fastest", "split_sentences": "paragraphs", "tag_handling": "markdown", "tag_handling_version": "v3"}),
        serde_json::json!({"translations": [{"detected_source_language": "EN", "text": "Hallo"}]}),
    )
    .await;
    client
        .translate_text(["Hello"], "DE")
        .formality("very_formal")
        .model_type("fastest")
        .split_sentences("paragraphs")
        .tag_handling("markdown")
        .tag_handling_version(String::from("v3"))
        .send()
        .await
        .expect("unknown option values must be sent as given");
}

#[tokio::test]
async fn translate_known_strings_send_the_member_value() {
    let (_s, client) = expect_translate(
        serde_json::json!({"text": ["Hello"], "target_lang": "DE", "formality": "prefer_less", "split_sentences": "0"}),
        serde_json::json!({"translations": [{"detected_source_language": "EN", "text": "Hallo"}]}),
    )
    .await;
    client
        .translate_text(["Hello"], "DE")
        .formality("prefer_less")
        .split_sentences(SentenceSplittingMode::Off)
        .send()
        .await
        .expect("enum options must serialize exactly");
    assert_eq!(Formality::from("prefer_less"), Formality::PreferLess);
    assert_eq!(
        SentenceSplittingMode::from("nonewlines"),
        SentenceSplittingMode::NoNewlines
    );
}

#[tokio::test]
async fn translate_unknown_response_enum_values_are_kept() {
    let (_s, client) = expect_translate(
        serde_json::json!({"text": ["Hello"], "target_lang": "DE"}),
        serde_json::json!({"translations": [{"detected_source_language": "EN", "text": "Hallo", "model_type_used": "next_gen", "tag_handling_version": "v3"}]}),
    )
    .await;
    let out = client
        .translate_text(["Hello"], "DE")
        .send()
        .await
        .expect("an unknown enum value must not fail the call");
    assert_eq!(
        out[0].model_type_used,
        Some(ModelType::Other("next_gen".to_string()))
    );
    assert_eq!(
        out[0].tag_handling_version,
        Some(TagHandlingVersion::Other("v3".to_string()))
    );
    assert_eq!(
        out[0].model_type_used.as_ref().unwrap().as_str(),
        "next_gen"
    );
}
