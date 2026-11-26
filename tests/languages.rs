use deepl::{DeepLClient, Error, GlossaryLanguagePair, LanguageInclude, LanguageResourceName};
use serde_json::{json, Value};
use wiremock::matchers::{header, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn client(server: &MockServer) -> DeepLClient {
    DeepLClient::builder("k")
        .server_url(server.uri())
        .build()
        .unwrap()
}

/// Mounts `GET /v3/languages` answering `body`; it must be called once.
async fn mount_languages(server: &MockServer, resource: &str, body: Value) {
    Mock::given(method("GET"))
        .and(path("/v3/languages"))
        .and(query_param("resource", resource))
        .and(header("Authorization", "DeepL-Auth-Key k"))
        .respond_with(ResponseTemplate::new(200).set_body_json(body))
        .expect(1)
        .mount(server)
        .await;
}

/// The query string of the only request the server received.
async fn only_query(server: &MockServer) -> String {
    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 1);
    requests[0].url.query().unwrap_or_default().to_string()
}

fn translate_text_languages() -> Value {
    json!([
        { "lang": "de", "name": "German", "usable_as_source": true, "usable_as_target": true,
          "status": "stable", "features": { "formality": { "status": "stable" } } },
        { "lang": "en", "name": "English", "usable_as_source": true, "usable_as_target": false,
          "status": "stable", "features": {} },
        { "lang": "en-GB", "name": "English (British)", "usable_as_source": false,
          "usable_as_target": true, "status": "stable", "features": {} }
    ])
}

#[tokio::test]
async fn source_languages_read_v3_without_formality() {
    let server = MockServer::start().await;
    mount_languages(&server, "translate_text", translate_text_languages()).await;

    let langs = client(&server).get_source_languages().await.unwrap();

    assert_eq!(only_query(&server).await, "resource=translate_text");
    let codes: Vec<_> = langs.iter().map(|l| l.code.as_str()).collect();
    assert_eq!(codes, ["DE", "EN"]);
    assert_eq!(langs[1].name, "English");
    assert!(langs.iter().all(|l| l.supports_formality.is_none()));
}

#[tokio::test]
async fn target_languages_read_v3_with_formality_from_features() {
    let server = MockServer::start().await;
    mount_languages(&server, "translate_text", translate_text_languages()).await;

    let langs = client(&server).get_target_languages().await.unwrap();

    assert_eq!(only_query(&server).await, "resource=translate_text");
    let codes: Vec<_> = langs.iter().map(|l| l.code.as_str()).collect();
    assert_eq!(codes, ["DE", "EN-GB"]);
    assert_eq!(langs[1].name, "English (British)");
    assert_eq!(langs[0].supports_formality, Some(true));
    assert_eq!(langs[1].supports_formality, Some(false));
}

#[tokio::test]
async fn glossary_languages_pair_sources_with_other_targets() {
    let server = MockServer::start().await;
    mount_languages(
        &server,
        "glossary",
        json!([
            { "lang": "de", "name": "German", "usable_as_source": true,
              "usable_as_target": true, "status": "stable", "features": {} },
            { "lang": "en", "name": "English", "usable_as_source": true,
              "usable_as_target": true, "status": "stable", "features": {} },
            { "lang": "ja", "name": "Japanese", "usable_as_source": false,
              "usable_as_target": true, "status": "beta", "features": {} }
        ]),
    )
    .await;

    let pairs = client(&server).get_glossary_languages().await.unwrap();

    assert_eq!(only_query(&server).await, "resource=glossary");
    let pair = |s: &str, t: &str| GlossaryLanguagePair {
        source_lang: s.to_string(),
        target_lang: t.to_string(),
    };
    assert_eq!(
        pairs,
        [
            pair("DE", "EN"),
            pair("DE", "JA"),
            pair("EN", "DE"),
            pair("EN", "JA")
        ]
    );
}

#[tokio::test]
async fn language_resources_key_features_by_name() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v3/languages/resources"))
        .and(header("Authorization", "DeepL-Auth-Key k"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([
            { "name": "translate_text", "features": [
                { "name": "formality", "needs_target_support": true },
                { "name": "glossary", "needs_source_support": true, "needs_target_support": true },
                { "name": "auto_detection" }
            ] },
            { "name": "example_documents", "features": [] }
        ])))
        .expect(1)
        .mount(&server)
        .await;

    let resources = client(&server).get_language_resources().await.unwrap();

    assert_eq!(only_query(&server).await, "");
    assert_eq!(resources.len(), 2);
    assert_eq!(resources[0].name, LanguageResourceName::TranslateText);
    let features = &resources[0].features;
    assert_eq!(features.len(), 3);
    assert!(!features["formality"].needs_source_support);
    assert!(features["formality"].needs_target_support);
    assert!(features["glossary"].needs_source_support);
    assert!(features["glossary"].needs_target_support);
    assert_eq!(features["auto_detection"].name, "auto_detection");
    assert!(!features["auto_detection"].needs_target_support);
    assert_eq!(
        resources[1].name,
        LanguageResourceName::Other("example_documents".to_string())
    );
    assert!(resources[1].features.is_empty());
}

#[tokio::test]
async fn languages_for_resource_send_each_include_and_keep_wire_codes() {
    let server = MockServer::start().await;
    mount_languages(
        &server,
        "write",
        json!([
            { "lang": "en-US", "name": "English (American)", "usable_as_source": true,
              "usable_as_target": false, "status": "beta",
              "features": { "tone": { "status": "beta" }, "writing_style": { "status": "stable" } } },
            { "lang": "de", "name": "German", "usable_as_source": false,
              "usable_as_target": true, "status": "stable", "features": {} }
        ]),
    )
    .await;

    let langs = client(&server)
        .get_languages_for_resource(LanguageResourceName::Write)
        .include([LanguageInclude::Beta, LanguageInclude::External])
        .send()
        .await
        .unwrap();

    assert_eq!(
        only_query(&server).await,
        "resource=write&include=beta&include=external"
    );
    assert_eq!(langs.len(), 2);
    assert_eq!(langs[0].code, "en-US");
    assert_eq!(langs[0].name, "English (American)");
    assert_eq!(langs[0].status, "beta");
    assert!(langs[0].usable_as_source);
    assert!(!langs[0].usable_as_target);
    assert_eq!(langs[0].features.len(), 2);
    assert_eq!(langs[0].features["tone"].status, "beta");
    assert_eq!(langs[0].features["writing_style"].status, "stable");
    assert!(!langs[1].usable_as_source);
    assert!(langs[1].usable_as_target);
    assert!(langs[1].features.is_empty());
}

#[tokio::test]
async fn languages_for_resource_send_any_string_percent_encoded() {
    let server = MockServer::start().await;
    mount_languages(&server, "new resource", json!([])).await;

    let langs = client(&server)
        .get_languages_for_resource("new resource")
        .include(["early access"])
        .send()
        .await
        .unwrap();

    assert!(langs.is_empty());
    assert_eq!(
        only_query(&server).await,
        "resource=new%20resource&include=early%20access"
    );
}

#[tokio::test]
async fn languages_for_an_empty_resource_is_an_argument_error() {
    let server = MockServer::start().await;

    let err = client(&server)
        .get_languages_for_resource("")
        .send()
        .await
        .unwrap_err();

    assert!(matches!(err, Error::Argument(_)), "got {err:?}");
    assert!(server.received_requests().await.unwrap().is_empty());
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
