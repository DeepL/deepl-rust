//! Offline translation memory tests: the listing against wiremock, with the
//! exact outgoing request declared and the parsed response.

use deepl::DeepLClient;
use serde_json::json;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

#[tokio::test]
async fn list_translation_memories_parses_the_memories() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v3/translation_memories"))
        .and(header("Authorization", "DeepL-Auth-Key k"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "translation_memories": [{
                "translation_memory_id": "a74d88fb-ed2a-4943-a664-a4512398b994",
                "name": "My TM",
                "source_language": "en",
                "target_languages": ["de", "fr"],
                "segment_count": 1024
            }],
            "total_count": 1
        })))
        .expect(1)
        .mount(&server)
        .await;
    let client = DeepLClient::builder("k")
        .server_url(server.uri())
        .build()
        .unwrap();
    let tms = client.list_translation_memories().await.unwrap();
    assert_eq!(tms.len(), 1);
    assert_eq!(
        tms[0].translation_memory_id,
        "a74d88fb-ed2a-4943-a664-a4512398b994"
    );
    assert_eq!(tms[0].name, "My TM");
    assert_eq!(tms[0].source_language, "en");
    assert_eq!(tms[0].target_languages, vec!["de", "fr"]);
    assert_eq!(tms[0].segment_count, 1024);
}
