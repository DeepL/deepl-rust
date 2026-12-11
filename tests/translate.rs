use deepl::{
    DeepLClient, Formality, ModelType, OnNoMatch, SentenceSplittingMode, TagHandlingMode,
    TagHandlingVersion, TranslationCustomizations, TranslationMemoryCustomization,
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
        .translate_text("Hello, world!", "DE")
        .send()
        .await
        .expect("translation should succeed");

    assert_eq!(out.text, "Hallo, Welt!");
    assert_eq!(out.detected_source_lang, "EN");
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
        .translate_text("Hello", "DE")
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
        .translate_text("Hello", "DE")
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
        serde_json::json!({"text": ["Hello, world!"], "target_lang": "DE", "show_billed_characters": true}),
        serde_json::json!({"translations": [{"detected_source_language": "EN", "text": "Hallo, Welt!"}]}),
    )
    .await;
    let out = client
        .translate_text("Hello, world!", "DE")
        .send()
        .await
        .expect("request matches the expected body and response decodes");
    assert_eq!(out.text, "Hallo, Welt!");
    assert_eq!(out.detected_source_lang, "EN");
}

#[tokio::test]
async fn translate_formality_serializes_to_spec() {
    let (_s, client) = expect_translate(
        serde_json::json!({"text": ["Hello"], "target_lang": "DE", "show_billed_characters": true, "formality": "more"}),
        serde_json::json!({"translations": [{"detected_source_language": "EN", "text": "Guten Tag"}]}),
    )
    .await;
    client
        .translate_text("Hello", "DE")
        .formality(deepl::Formality::More)
        .send()
        .await
        .expect("formality=more must serialize exactly");
}

#[tokio::test]
async fn translate_split_sentences_serializes_to_spec() {
    let (_s, client) = expect_translate(
        serde_json::json!({"text": ["a
b"], "target_lang": "DE", "show_billed_characters": true, "split_sentences": "nonewlines"}),
        serde_json::json!({"translations": [{"detected_source_language": "EN", "text": "a
b"}]}),
    )
    .await;
    client
        .translate_text("a\nb", "DE")
        .split_sentences(SentenceSplittingMode::NoNewlines)
        .send()
        .await
        .expect("split_sentences=nonewlines must serialize exactly");
}

#[tokio::test]
async fn translate_preserve_formatting_and_context() {
    let (_s, client) = expect_translate(
        serde_json::json!({"text": ["Hello"], "target_lang": "DE", "show_billed_characters": true, "preserve_formatting": true, "context": "greeting"}),
        serde_json::json!({"translations": [{"detected_source_language": "EN", "text": "Hallo"}]}),
    )
    .await;
    client
        .translate_text("Hello", "DE")
        .preserve_formatting(true)
        .context("greeting")
        .send()
        .await
        .expect("preserve_formatting + context must serialize exactly");
}

#[allow(deprecated)]
#[tokio::test]
async fn translate_glossary_and_style() {
    let (_s, client) = expect_translate(
        serde_json::json!({"text": ["Hello"], "target_lang": "DE", "show_billed_characters": true, "source_lang": "EN", "glossary_id": "def3a26b-3e84-45b3-84ae-0c0aaf3525f7", "style_id": "7ff9bfd6-cd85-4190-8503-d6215a321519"}),
        serde_json::json!({"translations": [{"detected_source_language": "EN", "text": "Hallo"}]}),
    )
    .await;
    client
        .translate_text("Hello", "DE")
        .source_lang("EN")
        .glossary("def3a26b-3e84-45b3-84ae-0c0aaf3525f7")
        .style_rule("7ff9bfd6-cd85-4190-8503-d6215a321519")
        .send()
        .await
        .expect("glossary + style_rule must serialize exactly");
}

#[tokio::test]
async fn translate_model_type_and_billed_characters() {
    let (_s, client) = expect_translate(
        serde_json::json!({"text": ["Hello"], "target_lang": "DE", "show_billed_characters": true, "model_type": "prefer_quality_optimized"}),
        serde_json::json!({"translations": [{"detected_source_language": "EN", "text": "Hallo", "billed_characters": 5, "model_type_used": "quality_optimized"}]}),
    )
    .await;
    let out = client
        .translate_text("Hello", "DE")
        .model_type(ModelType::PreferQualityOptimized)
        .send()
        .await
        .expect("model_type + show_billed_characters must serialize exactly");
    assert_eq!(out.billed_characters, 5);
    assert_eq!(out.model_type_used, Some(ModelType::QualityOptimized));
}

#[tokio::test]
async fn translate_tag_handling_xml() {
    let (_s, client) = expect_translate(
        serde_json::json!({"text": ["<p>Hello</p>"], "target_lang": "DE", "show_billed_characters": true, "tag_handling": "xml", "outline_detection": false, "splitting_tags": ["p"], "non_splitting_tags": ["b"], "ignore_tags": ["code"]}),
        serde_json::json!({"translations": [{"detected_source_language": "EN", "text": "<p>Hallo</p>", "tag_handling_version": "v2"}]}),
    )
    .await;
    let out = client
        .translate_text("<p>Hello</p>", "DE")
        .tag_handling(TagHandlingMode::Xml)
        .outline_detection(false)
        .splitting_tags(["p"])
        .non_splitting_tags(["b"])
        .ignore_tags(["code"])
        .send()
        .await
        .expect("tag_handling option set must serialize exactly");
    assert_eq!(out.tag_handling_version, Some(TagHandlingVersion::V2));
}

#[allow(deprecated)]
#[tokio::test]
async fn translate_glossary_ids() {
    let (_s, client) = expect_translate(
        serde_json::json!({"text": ["Hello"], "target_lang": "DE", "show_billed_characters": true, "source_lang": "EN", "glossary_ids": ["def3a26b-3e84-45b3-84ae-0c0aaf3525f7", "a1b2c3d4-0000-0000-0000-000000000000"]}),
        serde_json::json!({"translations": [{"detected_source_language": "EN", "text": "Hallo"}]}),
    )
    .await;
    client
        .translate_text("Hello", "DE")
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
        serde_json::json!({"text": ["<b>Hello</b>"], "target_lang": "DE", "show_billed_characters": true, "tag_handling": "html", "tag_handling_version": "v2"}),
        serde_json::json!({"translations": [{"detected_source_language": "EN", "text": "<b>Hallo</b>", "tag_handling_version": "v2"}]}),
    )
    .await;
    let out = client
        .translate_text("<b>Hello</b>", "DE")
        .tag_handling(TagHandlingMode::Html)
        .tag_handling_version(TagHandlingVersion::V2)
        .send()
        .await
        .expect("tag_handling_version must serialize exactly");
    assert_eq!(out.tag_handling_version, Some(TagHandlingVersion::V2));
}

#[allow(deprecated)]
#[tokio::test]
async fn translate_translation_memory() {
    let (_s, client) = expect_translate(
        serde_json::json!({"text": ["Hello"], "target_lang": "DE", "show_billed_characters": true, "translation_memory_id": "a74d88fb-ed2a-4943-a664-a4512398b994", "translation_memory_threshold": 80}),
        serde_json::json!({"translations": [{"detected_source_language": "EN", "text": "Hallo"}]}),
    )
    .await;
    client
        .translate_text("Hello", "DE")
        .translation_memory("a74d88fb-ed2a-4943-a664-a4512398b994")
        .translation_memory_threshold(80)
        .send()
        .await
        .expect("translation memory options must serialize exactly");
}

#[allow(deprecated)]
#[tokio::test]
async fn translate_custom_instructions() {
    let (_s, client) = expect_translate(
        serde_json::json!({"text": ["Hello"], "target_lang": "DE", "show_billed_characters": true, "custom_instructions": ["Use a friendly, diplomatic tone"]}),
        serde_json::json!({"translations": [{"detected_source_language": "EN", "text": "Hallo"}]}),
    )
    .await;
    client
        .translate_text("Hello", "DE")
        .custom_instructions(["Use a friendly, diplomatic tone"])
        .send()
        .await
        .expect("custom_instructions must serialize exactly");
}

#[tokio::test]
async fn translate_enum_options_accept_any_string() {
    let (_s, client) = expect_translate(
        serde_json::json!({"text": ["Hello"], "target_lang": "DE", "show_billed_characters": true, "formality": "very_formal", "model_type": "fastest", "split_sentences": "paragraphs", "tag_handling": "markdown", "tag_handling_version": "v3"}),
        serde_json::json!({"translations": [{"detected_source_language": "EN", "text": "Hallo"}]}),
    )
    .await;
    client
        .translate_text("Hello", "DE")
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
        serde_json::json!({"text": ["Hello"], "target_lang": "DE", "show_billed_characters": true, "formality": "prefer_less", "split_sentences": "0"}),
        serde_json::json!({"translations": [{"detected_source_language": "EN", "text": "Hallo"}]}),
    )
    .await;
    client
        .translate_text("Hello", "DE")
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
        serde_json::json!({"text": ["Hello"], "target_lang": "DE", "show_billed_characters": true}),
        serde_json::json!({"translations": [{"detected_source_language": "EN", "text": "Hallo", "model_type_used": "next_gen", "tag_handling_version": "v3"}]}),
    )
    .await;
    let out = client
        .translate_text("Hello", "DE")
        .send()
        .await
        .expect("an unknown enum value must not fail the call");
    assert_eq!(out, out.clone());
    assert_eq!(out.model_type_used, Some(ModelType::from("next_gen")));
    assert_eq!(
        out.tag_handling_version,
        Some(TagHandlingVersion::from("v3"))
    );
    assert!(
        matches!(&out.model_type_used, Some(ModelType::Unknown(v)) if v.as_str() == "next_gen"),
        "{:?}",
        out.model_type_used
    );
}

#[tokio::test]
async fn translate_texts_returns_one_result_per_text() {
    let (_s, client) = expect_translate(
        serde_json::json!({"text": ["Hello", "Goodbye"], "target_lang": "DE", "show_billed_characters": true}),
        serde_json::json!({"translations": [
            {"detected_source_language": "EN", "text": "Hallo", "billed_characters": 5},
            {"detected_source_language": "EN", "text": "Auf Wiedersehen", "billed_characters": 7}
        ]}),
    )
    .await;
    let out = client
        .translate_texts(["Hello", "Goodbye"], "DE")
        .send()
        .await
        .expect("a list of texts must serialize exactly");
    assert_eq!(out.len(), 2);
    assert_eq!(out[0].text, "Hallo");
    assert_eq!(out[0].billed_characters, 5);
    assert_eq!(out[1].text, "Auf Wiedersehen");
    assert_eq!(out[1].billed_characters, 7);
}

#[tokio::test]
async fn translate_texts_with_one_text_returns_a_list() {
    let (_s, client) = expect_translate(
        serde_json::json!({"text": ["Hello"], "target_lang": "DE", "show_billed_characters": true}),
        serde_json::json!({"translations": [{"detected_source_language": "EN", "text": "Hallo", "billed_characters": 5}]}),
    )
    .await;
    let out: Vec<deepl::TextResult> = client
        .translate_texts(vec![String::from("Hello")], "DE")
        .send()
        .await
        .expect("a one-element list must serialize exactly");
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].text, "Hallo");
}

#[tokio::test]
async fn translate_text_parses_billed_characters_and_absent_optional_fields() {
    let (_s, client) = expect_translate(
        serde_json::json!({"text": ["Hello"], "target_lang": "DE", "show_billed_characters": true}),
        serde_json::json!({"translations": [{"detected_source_language": "EN", "text": "Hallo", "billed_characters": 5}]}),
    )
    .await;
    let out = client
        .translate_text("Hello", "DE")
        .send()
        .await
        .expect("show_billed_characters must always be sent");
    assert_eq!(out.text, "Hallo");
    assert_eq!(out.detected_source_lang, "EN");
    assert_eq!(out.billed_characters, 5);
    assert_eq!(out.model_type_used, None);
    assert_eq!(out.tag_handling_version, None);
    assert_eq!(out.customizations, None);
}

#[tokio::test]
async fn translate_billed_characters_turned_off_reads_as_zero() {
    let (_s, client) = expect_translate(
        serde_json::json!({"text": ["Hello"], "target_lang": "DE", "show_billed_characters": false}),
        serde_json::json!({"translations": [{"detected_source_language": "EN", "text": "Hallo"}]}),
    )
    .await;
    let out = client
        .translate_text("Hello", "DE")
        .extra_body_parameters([("show_billed_characters", serde_json::json!(false))])
        .send()
        .await
        .expect("extra_body_parameters must replace show_billed_characters");
    assert_eq!(out.billed_characters, 0);
}

#[allow(deprecated)]
#[tokio::test]
async fn translate_resource_options_accept_the_resource_objects() {
    let glossary: deepl::MultilingualGlossaryInfo = serde_json::from_value(serde_json::json!({
        "glossary_id": "def3a26b-3e84-45b3-84ae-0c0aaf3525f7",
        "name": "g", "dictionaries": [], "creation_time": "2026-11-26T00:00:00Z"
    }))
    .unwrap();
    let style_rule: deepl::StyleRuleInfo = serde_json::from_value(serde_json::json!({
        "style_id": "7ff9bfd6-cd85-4190-8503-d6215a321519", "name": "s", "language": "de",
        "version": 1, "creation_time": "2026-11-26T00:00:00Z", "updated_time": "2026-11-26T00:00:00Z"
    }))
    .unwrap();
    let memory: deepl::TranslationMemoryInfo = serde_json::from_value(serde_json::json!({
        "translation_memory_id": "a74d88fb-ed2a-4943-a664-a4512398b994", "name": "m",
        "source_language": "en", "target_languages": ["de"], "segment_count": 1
    }))
    .unwrap();
    let (_s, client) = expect_translate(
        serde_json::json!({"text": ["Hello"], "target_lang": "DE", "show_billed_characters": true, "source_lang": "EN",
            "glossary_id": "def3a26b-3e84-45b3-84ae-0c0aaf3525f7",
            "style_id": "7ff9bfd6-cd85-4190-8503-d6215a321519",
            "style_profile_id": "c4b1a2f0-1111-2222-3333-444455556666",
            "translation_memory_id": "a74d88fb-ed2a-4943-a664-a4512398b994"}),
        serde_json::json!({"translations": [{"detected_source_language": "EN", "text": "Hallo"}]}),
    )
    .await;
    client
        .translate_text("Hello", "DE")
        .source_lang("EN")
        .glossary(&glossary)
        .style_rule(&style_rule)
        .style_profile(String::from("c4b1a2f0-1111-2222-3333-444455556666"))
        .translation_memory(&memory)
        .send()
        .await
        .expect("resource objects must be sent as their IDs");
}

#[allow(deprecated)]
#[tokio::test]
async fn translate_glossary_ids_accept_glossary_objects() {
    let glossary: deepl::MultilingualGlossaryInfo = serde_json::from_value(serde_json::json!({
        "glossary_id": "def3a26b-3e84-45b3-84ae-0c0aaf3525f7",
        "name": "g", "dictionaries": [], "creation_time": "2026-11-26T00:00:00Z"
    }))
    .unwrap();
    let (_s, client) = expect_translate(
        serde_json::json!({"text": ["Hello"], "target_lang": "DE", "show_billed_characters": true, "source_lang": "EN",
            "glossary_ids": ["def3a26b-3e84-45b3-84ae-0c0aaf3525f7"]}),
        serde_json::json!({"translations": [{"detected_source_language": "EN", "text": "Hallo"}]}),
    )
    .await;
    client
        .translate_text("Hello", "DE")
        .source_lang("EN")
        .glossary_ids([&glossary])
        .send()
        .await
        .expect("glossary objects must be sent as their IDs");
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
        matches!(result, Err(deepl::Error::Argument { .. })),
        "expected Error::Argument, got {result:?}"
    );
}

#[tokio::test]
async fn translate_text_rejects_an_empty_text() {
    let (_s, client) = no_request_client().await;
    assert_argument(client.translate_text("", "DE").send().await);
}

#[tokio::test]
async fn translate_texts_rejects_an_empty_text_in_the_list() {
    let (_s, client) = no_request_client().await;
    assert_argument(client.translate_texts(["Hello", ""], "DE").send().await);
}

#[tokio::test]
async fn translate_text_rejects_an_empty_target_lang() {
    let (_s, client) = no_request_client().await;
    assert_argument(client.translate_text("Hello", "").send().await);
}

#[tokio::test]
async fn translate_text_rejects_an_empty_source_lang() {
    let (_s, client) = no_request_client().await;
    assert_argument(
        client
            .translate_text("Hello", "DE")
            .source_lang("")
            .send()
            .await,
    );
}

#[allow(deprecated)]
#[tokio::test]
async fn translate_text_rejects_glossary_with_glossary_ids() {
    let (_s, client) = no_request_client().await;
    let result = client
        .translate_text("Hello", "DE")
        .source_lang("EN")
        .glossary("g1")
        .glossary_ids(["g2"])
        .send()
        .await;
    assert_argument(result);
}

#[allow(deprecated)]
#[tokio::test]
async fn translate_text_rejects_more_than_five_glossary_ids() {
    let (_s, client) = no_request_client().await;
    let result = client
        .translate_text("Hello", "DE")
        .source_lang("EN")
        .glossary_ids(["g1", "g2", "g3", "g4", "g5", "g6"])
        .send()
        .await;
    assert_argument(result);
}

#[allow(deprecated)]
#[tokio::test]
async fn translate_text_rejects_a_threshold_without_translation_memory() {
    let (_s, client) = no_request_client().await;
    let result = client
        .translate_text("Hello", "DE")
        .translation_memory_threshold(80)
        .send()
        .await;
    assert_argument(result);
}

#[allow(deprecated)]
#[tokio::test]
async fn translate_text_rejects_a_threshold_above_100() {
    let (_s, client) = no_request_client().await;
    let result = client
        .translate_text("Hello", "DE")
        .translation_memory("a74d88fb-ed2a-4943-a664-a4512398b994")
        .translation_memory_threshold(101)
        .send()
        .await;
    assert_argument(result);
}

#[tokio::test]
async fn translate_text_without_a_result_is_an_api_error_without_a_status() {
    let (_s, client) = expect_translate(
        serde_json::json!({"text": ["Hello"], "target_lang": "DE", "show_billed_characters": true}),
        serde_json::json!({"translations": []}),
    )
    .await;
    let err = client
        .translate_text("Hello", "DE")
        .send()
        .await
        .unwrap_err();
    assert!(
        matches!(err, deepl::Error::Api { status: None, .. }),
        "{err:?}"
    );
}

#[tokio::test]
async fn translate_customizations_serialize_to_spec() {
    let glossary: deepl::MultilingualGlossaryInfo = serde_json::from_value(serde_json::json!({
        "glossary_id": "def3a26b-3e84-45b3-84ae-0c0aaf3525f7",
        "name": "g", "dictionaries": [], "creation_time": "2026-11-26T00:00:00Z"
    }))
    .unwrap();
    let style_rule: deepl::StyleRuleInfo = serde_json::from_value(serde_json::json!({
        "style_id": "7ff9bfd6-cd85-4190-8503-d6215a321519", "name": "s", "language": "de",
        "version": 1, "creation_time": "2026-11-26T00:00:00Z", "updated_time": "2026-11-26T00:00:00Z"
    }))
    .unwrap();
    let memory: deepl::TranslationMemoryInfo = serde_json::from_value(serde_json::json!({
        "translation_memory_id": "a74d88fb-ed2a-4943-a664-a4512398b994", "name": "m",
        "source_language": "en", "target_languages": ["de"], "segment_count": 1
    }))
    .unwrap();
    let (_s, client) = expect_translate(
        serde_json::json!({"text": ["Hello"], "target_lang": "DE", "show_billed_characters": true, "source_lang": "EN",
            "customizations": {
                "glossary_ids": ["def3a26b-3e84-45b3-84ae-0c0aaf3525f7", "a1b2c3d4-0000-0000-0000-000000000000"],
                "style_rule_id": "7ff9bfd6-cd85-4190-8503-d6215a321519",
                "custom_instructions": ["Use a friendly, diplomatic tone"],
                "translation_memories": [
                    {"id": "a74d88fb-ed2a-4943-a664-a4512398b994", "threshold": 80},
                    {"id": "b85e99fc-0000-0000-0000-000000000000"}
                ],
                "example_document_ids": ["e1d2c3b4-0000-0000-0000-000000000000"],
                "on_no_match": "skip"
            }}),
        serde_json::json!({"translations": [{"detected_source_language": "EN", "text": "Hallo"}]}),
    )
    .await;
    client
        .translate_text("Hello", "DE")
        .source_lang("EN")
        .customizations(
            TranslationCustomizations::new()
                .glossary_ids([
                    deepl::MultilingualGlossaryRef::from(&glossary),
                    "a1b2c3d4-0000-0000-0000-000000000000".into(),
                ])
                .style_rule(&style_rule)
                .custom_instructions(["Use a friendly, diplomatic tone"])
                .translation_memories([
                    TranslationMemoryCustomization::new(&memory).threshold(80),
                    TranslationMemoryCustomization::new("b85e99fc-0000-0000-0000-000000000000"),
                ])
                .example_document_ids(["e1d2c3b4-0000-0000-0000-000000000000"])
                .on_no_match(OnNoMatch::Skip),
        )
        .send()
        .await
        .expect("customizations must serialize exactly");
}

#[tokio::test]
async fn translate_empty_customizations_are_sent_as_an_empty_object() {
    let (_s, client) = expect_translate(
        serde_json::json!({"text": ["Hello"], "target_lang": "DE", "show_billed_characters": true, "customizations": {}}),
        serde_json::json!({"translations": [{"detected_source_language": "EN", "text": "Hallo"}]}),
    )
    .await;
    client
        .translate_text("Hello", "DE")
        .customizations(TranslationCustomizations::new())
        .send()
        .await
        .expect("empty customizations must be sent as {}");
}

#[tokio::test]
async fn translate_on_no_match_accepts_any_string() {
    let (_s, client) = expect_translate(
        serde_json::json!({"text": ["Hello"], "target_lang": "DE", "show_billed_characters": true,
            "customizations": {"on_no_match": "x"}}),
        serde_json::json!({"translations": [{"detected_source_language": "EN", "text": "Hallo"}]}),
    )
    .await;
    client
        .translate_text("Hello", "DE")
        .customizations(TranslationCustomizations::new().on_no_match("x"))
        .send()
        .await
        .expect("an unknown on_no_match value must be sent as given");
}

#[tokio::test]
#[allow(deprecated)]
async fn translate_text_rejects_customizations_with_a_flat_option() {
    type Builder = deepl::TranslateText<deepl::TextResult>;
    type SetOption = fn(Builder) -> Builder;
    let cases: [(&str, SetOption); 7] = [
        ("glossary", |b| b.glossary("g1")),
        ("glossary_ids", |b| b.glossary_ids(Vec::<&str>::new())),
        ("style_rule", |b| b.style_rule("s1")),
        ("style_profile", |b| b.style_profile("p1")),
        ("translation_memory", |b| b.translation_memory("t1")),
        ("translation_memory_threshold", |b| {
            b.translation_memory_threshold(80)
        }),
        ("custom_instructions", |b| {
            b.custom_instructions(Vec::<String>::new())
        }),
    ];
    let (_s, client) = no_request_client().await;
    for (setter, set) in cases {
        let request = client
            .translate_text("Hello", "DE")
            .source_lang("EN")
            .customizations(TranslationCustomizations::new());
        match set(request).send().await {
            Err(deepl::Error::Argument { message, .. }) => assert_eq!(
                message,
                format!("Specify either {setter} or customizations, not both.")
            ),
            other => panic!("{setter}: expected Error::Argument, got {other:?}"),
        }
    }
}

#[tokio::test]
#[allow(deprecated)]
async fn translate_text_conflict_names_the_first_flat_option() {
    let (_s, client) = no_request_client().await;
    let result = client
        .translate_text("Hello", "DE")
        .custom_instructions(["Be brief"])
        .style_rule("s1")
        .customizations(TranslationCustomizations::new())
        .send()
        .await;
    match result {
        Err(deepl::Error::Argument { message, .. }) => assert_eq!(
            message,
            "Specify either style_rule or customizations, not both."
        ),
        other => panic!("expected Error::Argument, got {other:?}"),
    }
}

#[tokio::test]
async fn translate_text_parses_the_customizations_response() {
    let (_s, client) = expect_translate(
        serde_json::json!({"text": ["Hello", "Bye"], "target_lang": "DE", "show_billed_characters": true}),
        serde_json::json!({"translations": [
            {"detected_source_language": "EN", "text": "Hallo", "customizations": {
                "glossary_ids": [],
                "skipped_translation_memories": [
                    {"translation_memory_id": "a74d88fb-ed2a-4943-a664-a4512398b994", "reason": "not_found"}
                ],
                "translation_memory_search_capped": true
            }},
            {"detected_source_language": "EN", "text": "Tschüss", "customizations": {
                "skipped_translation_memories": [{}]
            }}
        ]}),
    )
    .await;
    let out = client
        .translate_texts(["Hello", "Bye"], "DE")
        .send()
        .await
        .expect("customizations response must parse");

    let first = out[0]
        .customizations
        .as_ref()
        .expect("first customizations");
    assert_eq!(first.glossary_ids.as_deref(), Some(&[][..]));
    let skipped = first.skipped_translation_memories.as_ref().unwrap();
    assert_eq!(
        skipped[0].translation_memory_id.as_deref(),
        Some("a74d88fb-ed2a-4943-a664-a4512398b994")
    );
    assert_eq!(skipped[0].reason.as_deref(), Some("not_found"));
    assert_eq!(first.translation_memory_search_capped, Some(true));

    let second = out[1]
        .customizations
        .as_ref()
        .expect("second customizations");
    assert_eq!(out[1].text, "Tschüss");
    assert_eq!(second.glossary_ids, None);
    assert_eq!(second.translation_memory_search_capped, None);
    let entry = &second.skipped_translation_memories.as_ref().unwrap()[0];
    assert_eq!(entry.translation_memory_id, None);
    assert_eq!(entry.reason, None);
}

#[tokio::test]
async fn translate_show_translation_memory_matches_is_sent_when_set() {
    for show in [true, false] {
        let (_s, client) = expect_translate(
            serde_json::json!({"text": ["Hello"], "target_lang": "DE", "show_billed_characters": true,
                "show_translation_memory_matches": show}),
            serde_json::json!({"translations": [{"detected_source_language": "EN", "text": "Hallo"}]}),
        )
        .await;
        client
            .translate_text("Hello", "DE")
            .show_translation_memory_matches(show)
            .send()
            .await
            .expect("show_translation_memory_matches must be sent as set");
    }
}

#[tokio::test]
async fn translate_show_translation_memory_matches_combines_with_customizations_and_style_profile()
{
    let (_s, client) = expect_translate(
        serde_json::json!({"text": ["Hello"], "target_lang": "DE", "show_billed_characters": true,
            "show_translation_memory_matches": true,
            "customizations": {"translation_memories": [{"id": "a74d88fb-ed2a-4943-a664-a4512398b994"}]}}),
        serde_json::json!({"translations": [{"detected_source_language": "EN", "text": "Hallo"}]}),
    )
    .await;
    client
        .translate_text("Hello", "DE")
        .customizations(TranslationCustomizations::new().translation_memories([
            TranslationMemoryCustomization::new("a74d88fb-ed2a-4943-a664-a4512398b994"),
        ]))
        .show_translation_memory_matches(true)
        .send()
        .await
        .expect("show_translation_memory_matches must not conflict with customizations");

    let (_s, client) = expect_translate(
        serde_json::json!({"text": ["Hello"], "target_lang": "DE", "show_billed_characters": true,
            "show_translation_memory_matches": true,
            "style_profile_id": "3f1c9d0e-7a24-4b58-9c31-8f0e5d2a1b47"}),
        serde_json::json!({"translations": [{"detected_source_language": "EN", "text": "Hallo"}]}),
    )
    .await;
    client
        .translate_text("Hello", "DE")
        .style_profile("3f1c9d0e-7a24-4b58-9c31-8f0e5d2a1b47")
        .show_translation_memory_matches(true)
        .send()
        .await
        .expect("show_translation_memory_matches must combine with style_profile");
}

#[tokio::test]
async fn translate_text_parses_translation_memory_matches() {
    let (_s, client) = expect_translate(
        serde_json::json!({"text": ["Hello", "Bye", "Hi", "Yes"], "target_lang": "DE", "show_billed_characters": true}),
        serde_json::json!({"translations": [
            {"detected_source_language": "EN", "text": "Hallo Welt", "customizations": {
                "translation_memory_matches": [{
                    "translation_memory_id": "a74d88fb-ed2a-4943-a664-a4512398b994",
                    "segment_id": "8b1d5c2e-3f4a-4b6c-9d7e-0f1a2b3c4d5e",
                    "match_score": 87.5,
                    "text_ranges": [{"start": 0, "end": 5}, {"start": 5, "end": 10}]
                }]
            }},
            {"detected_source_language": "EN", "text": "Tschüss", "customizations": {
                "translation_memory_matches": [{"translation_memory_id": "a74d88fb-ed2a-4943-a664-a4512398b994"}]
            }},
            {"detected_source_language": "EN", "text": "Hi", "customizations": {
                "translation_memory_matches": []
            }},
            {"detected_source_language": "EN", "text": "Ja", "customizations": {
                "translation_memory_search_capped": true
            }}
        ]}),
    )
    .await;
    let out = client
        .translate_texts(["Hello", "Bye", "Hi", "Yes"], "DE")
        .send()
        .await
        .expect("translation_memory_matches must parse");

    let matches = out[0].customizations.as_ref().unwrap();
    let matches = matches.translation_memory_matches.as_ref().unwrap();
    assert_eq!(matches.len(), 1);
    let m = &matches[0];
    assert_eq!(
        m.translation_memory_id.as_deref(),
        Some("a74d88fb-ed2a-4943-a664-a4512398b994")
    );
    assert_eq!(
        m.segment_id.as_deref(),
        Some("8b1d5c2e-3f4a-4b6c-9d7e-0f1a2b3c4d5e")
    );
    assert_eq!(m.match_score, Some(87.5));
    let ranges = m.text_ranges.as_ref().unwrap();
    assert_eq!(ranges.len(), 2);
    assert_eq!((ranges[0].start, ranges[0].end), (0, 5));
    assert_eq!((ranges[1].start, ranges[1].end), (5, 10));

    let second = &out[1].customizations.as_ref().unwrap();
    let second = &second.translation_memory_matches.as_ref().unwrap()[0];
    assert_eq!(second.text_ranges, None);
    assert_eq!(second.segment_id, None);
    assert_eq!(second.match_score, None);

    let third = out[2].customizations.as_ref().unwrap();
    assert_eq!(third.translation_memory_matches.as_deref(), Some(&[][..]));

    let fourth = out[3].customizations.as_ref().unwrap();
    assert_eq!(fourth.translation_memory_matches, None);
}
