//! Client-configuration contract: the default and overridden `User-Agent` are
//! sent on requests, and free/pro endpoint detection routes correctly. The
//! User-Agent assertions work by mounting a mock that only matches when the
//! header is present with the expected value — so a missing/wrong UA fails the
//! request.

use deepl::DeepL;
use serde_json::json;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn usage_body() -> serde_json::Value {
    json!({ "character_count": 1, "character_limit": 100 })
}

#[tokio::test]
async fn default_user_agent_is_sent() {
    let server = MockServer::start().await;
    let expected = format!("deepl-rust/{}", env!("CARGO_PKG_VERSION"));
    Mock::given(method("GET"))
        .and(path("/v2/usage"))
        .and(header("user-agent", expected.as_str()))
        .respond_with(ResponseTemplate::new(200).set_body_json(usage_body()))
        .mount(&server)
        .await;

    let client = DeepL::builder("k:fx")
        .server_url(server.uri())
        .build()
        .unwrap();
    client
        .get_usage()
        .await
        .expect("the default deepl-rust User-Agent must be sent");
}

#[tokio::test]
async fn user_agent_override_is_sent() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v2/usage"))
        .and(header("user-agent", "my-app/1.2.3"))
        .respond_with(ResponseTemplate::new(200).set_body_json(usage_body()))
        .mount(&server)
        .await;

    let client = DeepL::builder("k:fx")
        .server_url(server.uri())
        .user_agent("my-app/1.2.3")
        .build()
        .unwrap();
    client
        .get_usage()
        .await
        .expect("the overridden User-Agent must be sent");
}

#[test]
fn free_pro_endpoint_detection() {
    // A :fx key routes to the free endpoint; a plain key to pro. Observable via
    // Debug, which prints the resolved base_url.
    let free = DeepL::new("abc:fx");
    let pro = DeepL::new("abc");
    assert!(format!("{free:?}").contains("api-free.deepl.com"));
    assert!(format!("{pro:?}").contains("https://api.deepl.com"));
}
