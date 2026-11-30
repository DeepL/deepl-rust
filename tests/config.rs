//! Client options: endpoint selection, auth key, headers, User-Agent and
//! constructor validation.

use deepl::{is_free_account_auth_key, DeepLClient, Error};
use serde_json::json;
use wiremock::matchers::{body_json, header, header_regex, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn usage_body() -> serde_json::Value {
    json!({ "character_count": 1, "character_limit": 100 })
}

async fn usage_server() -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v2/usage"))
        .respond_with(ResponseTemplate::new(200).set_body_json(usage_body()))
        .mount(&server)
        .await;
    server
}

async fn sent_header(server: &MockServer, name: &str) -> Vec<String> {
    let requests = server.received_requests().await.unwrap();
    requests[0]
        .headers
        .get_all(name)
        .iter()
        .map(|v| v.to_str().unwrap().to_string())
        .collect()
}

#[tokio::test]
async fn default_user_agent_carries_platform_info() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v2/usage"))
        .and(header_regex(
            "user-agent",
            r"^deepl-rust/[0-9.]+ \(\S+ \S+\) rustc/[0-9.]+\S*$",
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(usage_body()))
        .expect(1)
        .mount(&server)
        .await;

    let client = DeepLClient::builder("k:fx")
        .server_url(server.uri())
        .build()
        .unwrap();
    client.get_usage().await.unwrap();
}

#[tokio::test]
async fn platform_info_can_be_disabled_and_app_info_is_appended() {
    let server = usage_server().await;
    let client = DeepLClient::builder("k:fx")
        .server_url(server.uri())
        .send_platform_info(false)
        .app_info("my-app", "1.2.3")
        .build()
        .unwrap();
    client.get_usage().await.unwrap();
    assert_eq!(
        sent_header(&server, "user-agent").await,
        [format!(
            "deepl-rust/{} my-app/1.2.3",
            env!("CARGO_PKG_VERSION")
        )]
    );
}

#[tokio::test]
async fn auth_key_is_trimmed() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v2/usage"))
        .and(header("authorization", "DeepL-Auth-Key k:fx"))
        .respond_with(ResponseTemplate::new(200).set_body_json(usage_body()))
        .expect(1)
        .mount(&server)
        .await;
    let client = DeepLClient::builder(" \tk:fx\n")
        .server_url(server.uri())
        .build()
        .unwrap();
    client.get_usage().await.unwrap();
}

#[tokio::test]
async fn caller_headers_are_sent_and_replace_auth_and_user_agent() {
    let server = usage_server().await;
    let client = DeepLClient::builder("k:fx")
        .server_url(server.uri())
        .headers([
            ("X-Trace", "1"),
            ("authorization", "DeepL-Auth-Key other"),
            ("USER-AGENT", "my-agent/2"),
        ])
        .build()
        .unwrap();
    client.get_usage().await.unwrap();
    assert_eq!(sent_header(&server, "x-trace").await, ["1"]);
    assert_eq!(
        sent_header(&server, "authorization").await,
        ["DeepL-Auth-Key other"]
    );
    assert_eq!(sent_header(&server, "user-agent").await, ["my-agent/2"]);
}

#[tokio::test]
async fn caller_headers_do_not_replace_content_type() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v2/translate"))
        .and(header("content-type", "application/json"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "translations": [{ "detected_source_language": "EN", "text": "Hallo" }]
        })))
        .expect(1)
        .mount(&server)
        .await;
    let client = DeepLClient::builder("k:fx")
        .server_url(server.uri())
        .headers([("Content-Type", "text/plain")])
        .build()
        .unwrap();
    client.translate_text("Hello", "DE").send().await.unwrap();
}

#[tokio::test]
async fn extra_body_parameters_are_added_last_and_replace_sdk_fields() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v2/translate"))
        .and(body_json(json!({
            "text": ["Hello"], "target_lang": "FR", "show_billed_characters": true, "formality": null, "x_new": [1, 2]
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "translations": [{ "detected_source_language": "EN", "text": "Bonjour" }]
        })))
        .expect(1)
        .mount(&server)
        .await;
    let client = DeepLClient::builder("k:fx")
        .server_url(server.uri())
        .build()
        .unwrap();
    client
        .translate_text("Hello", "DE")
        .formality(deepl::Formality::More)
        .extra_body_parameters([
            ("target_lang", json!("FR")),
            ("formality", json!(null)),
            ("x_new", json!([1, 2])),
        ])
        .send()
        .await
        .unwrap();
}

#[tokio::test]
async fn a_path_prefix_in_server_url_is_kept() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/prefix/v2/usage"))
        .respond_with(ResponseTemplate::new(200).set_body_json(usage_body()))
        .expect(1)
        .mount(&server)
        .await;
    let client = DeepLClient::builder("k")
        .server_url(format!("{}/prefix/", server.uri()))
        .build()
        .unwrap();
    client.get_usage().await.unwrap();
}

#[test]
fn empty_auth_key_is_an_argument_error() {
    for key in ["", "  \n"] {
        assert!(matches!(DeepLClient::new(key), Err(Error::Argument { .. })));
    }
}

#[test]
fn server_url_must_be_an_absolute_http_url_with_a_host() {
    for url in [
        "api.deepl.com",
        "ftp://api.deepl.com",
        "http://",
        "file:///tmp/x",
        "",
    ] {
        let result = DeepLClient::builder("k").server_url(url).build();
        assert!(matches!(result, Err(Error::Argument { .. })), "{url}");
    }
    for url in ["http://example.com", "https://example.com:8443/base"] {
        assert!(
            DeepLClient::builder("k").server_url(url).build().is_ok(),
            "{url}"
        );
    }
}

#[test]
fn invalid_proxy_is_an_argument_error() {
    for proxy in ["not a url", "ftp://proxy:21", "http://"] {
        let result = DeepLClient::builder("k").proxy(proxy).build();
        assert!(matches!(result, Err(Error::Argument { .. })), "{proxy}");
    }
}

#[test]
fn invalid_header_is_an_argument_error() {
    let result = DeepLClient::builder("k")
        .headers([("bad name", "v")])
        .build();
    assert!(matches!(result, Err(Error::Argument { .. })));
}

#[test]
fn free_pro_endpoint_detection() {
    let free = DeepLClient::new("abc:fx").unwrap();
    let pro = DeepLClient::new("abc").unwrap();
    assert!(format!("{free:?}").contains("https://api-free.deepl.com"));
    assert!(format!("{pro:?}").contains("https://api.deepl.com"));
}

#[test]
fn is_free_account_auth_key_checks_the_fx_suffix() {
    assert!(is_free_account_auth_key("abc:fx"));
    assert!(!is_free_account_auth_key("abc"));
    assert!(!is_free_account_auth_key("abc:fx:x"));
    assert!(is_free_account_auth_key(" abc:fx \n"));
}

#[tokio::test]
async fn caller_headers_do_not_replace_content_length_host_or_transfer_encoding() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v2/translate"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "translations": [{ "detected_source_language": "EN", "text": "Hallo" }]
        })))
        .expect(1)
        .mount(&server)
        .await;
    let client = DeepLClient::builder("k:fx")
        .server_url(server.uri())
        .max_retries(0)
        .headers([
            ("Content-Length", "999"),
            ("Host", "other.example"),
            ("Transfer-Encoding", "gzip"),
        ])
        .build()
        .unwrap();
    client.translate_text("Hello", "DE").send().await.unwrap();

    let request = &server.received_requests().await.unwrap()[0];
    let body_len = request.body.len().to_string();
    let host = server.address().to_string();
    let get = |name: &str| {
        request
            .headers
            .get_all(name)
            .iter()
            .map(|v| v.to_str().unwrap().to_string())
            .collect::<Vec<_>>()
    };
    assert_eq!(get("content-length"), [body_len]);
    assert_eq!(get("host"), [host]);
    assert!(get("transfer-encoding").is_empty());
}

/// Request builders own a clone of the client, so a pending call can be moved
/// to another task.
#[tokio::test]
async fn a_pending_request_can_be_spawned() {
    fn spawnable<F: std::future::Future + Send + 'static>(future: F) -> F {
        future
    }
    let server = usage_server().await;
    let admin = deepl::DeepLAdminClient::builder("k")
        .server_url(server.uri())
        .build()
        .unwrap();
    let client = DeepLClient::builder("k")
        .server_url(server.uri())
        .build()
        .unwrap();
    let handle = deepl::DocumentHandle::new("id", "key");

    drop(spawnable(client.translate_text("Hello", "DE").send()));
    drop(spawnable(client.rephrase_texts(["a"]).send()));
    drop(spawnable(
        client.translate_document_wait_until_done(&handle).send(),
    ));
    drop(spawnable(
        client.translate_document("in.txt", "out.txt", "DE").send(),
    ));
    drop(spawnable(client.list_translation_memories().send()));
    drop(spawnable(admin.create_developer_key().send()));
    drop(handle);
    drop(admin);

    let pending = client.get_languages_for_resource("glossary");
    drop(client);
    let err = tokio::spawn(pending.send()).await.unwrap().unwrap_err();
    assert!(matches!(err, Error::NotFound { .. }), "{err:?}");
}
