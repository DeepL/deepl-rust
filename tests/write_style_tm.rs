//! Contract tests for write/rephrase, style rule lists, and the translation-
//! memory listing — each exercised over the real HTTP path against wiremock,
//! driven by the shared fixtures. A mock matches a fixture's exact
//! method/path/query/body, so a test passes only if the SDK serializes the
//! documented request precisely and decodes the typed response.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use deepl::{DeepL, NewCustomInstruction, Sleeper, Tone, WritingStyle};
use serde_json::{json, Value};
use wiremock::matchers::{body_json, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const INDEX: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/index.json"));

fn fixtures() -> Value {
    serde_json::from_str(INDEX).expect("fixtures/index.json parses")
}

fn fixture(idx: &Value, name: &str) -> Value {
    idx["fixtures"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["name"] == Value::String(name.to_string()))
        .unwrap_or_else(|| panic!("fixture {name} not found"))
        .clone()
}

#[derive(Clone)]
struct NoSleep;
impl Sleeper for NoSleep {
    fn sleep(&self, _dur: Duration) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        Box::pin(async {})
    }
}

/// Mount a mock matching a fixture's exact request (method, path, query, and —
/// when present — JSON body) and replying with its status + optional body, then
/// build a client pointed at it.
async fn seed(fx: &Value) -> (MockServer, DeepL) {
    let server = MockServer::start().await;
    let req = &fx["request"];
    let resp = &fx["response"];

    let mut m = Mock::given(method(req["method"].as_str().unwrap()))
        .and(path(req["path"].as_str().unwrap()));
    if let Some(body) = req.get("body") {
        if !body.is_null() {
            m = m.and(body_json(body.clone()));
        }
    }
    if let Some(query) = req.get("query").and_then(|q| q.as_object()) {
        for (k, v) in query {
            m = m.and(query_param(k.as_str(), v.as_str().unwrap()));
        }
    }

    let mut tmpl = ResponseTemplate::new(resp["status"].as_u64().unwrap() as u16);
    if let Some(body) = resp.get("body") {
        if !body.is_null() {
            tmpl = tmpl.set_body_json(body.clone());
        }
    }
    m.respond_with(tmpl).mount(&server).await;

    let client = DeepL::builder("k:fx")
        .server_url(server.uri())
        .sleeper(Arc::new(NoSleep))
        .build()
        .unwrap();
    (server, client)
}

const STYLE_ID: &str = "0c15f568-3e1c-446b-8281-e75d9855698e";
const INSTRUCTION_ID: &str = "11111111-2222-3333-4444-555555555555";

#[tokio::test]
async fn rephrase_serializes_writing_style_and_decodes() {
    let idx = fixtures();
    let (_s, client) = seed(&fixture(&idx, "write_rephrase")).await;
    let out = client
        .rephrase_text(["How are you?"])
        .target_lang("EN-US")
        .writing_style(WritingStyle::Business)
        .send()
        .await
        .expect("rephrase body must serialize exactly and the response decode");
    assert_eq!(out[0].text, "How are you doing today?");
    assert_eq!(out[0].detected_source_lang, "EN");
    assert_eq!(out[0].target_language, "EN-US");
}

#[test]
fn rephrase_enums_serialize_to_wire_values() {
    assert_eq!(
        serde_json::to_value(WritingStyle::PreferAcademic).unwrap(),
        Value::String("prefer_academic".to_string())
    );
    assert_eq!(
        serde_json::to_value(Tone::Diplomatic).unwrap(),
        Value::String("diplomatic".to_string())
    );
}

#[tokio::test]
async fn create_style_rule_serializes_and_decodes() {
    let idx = fixtures();
    let (_s, client) = seed(&fixture(&idx, "style_rule_create")).await;
    let rule = client
        .create_style_rule(
            "My Style",
            "en",
            Some(json!({"spelling-and-grammar-v2": {}})),
            vec![],
        )
        .await
        .expect("create body must serialize exactly and the response decode");
    assert_eq!(rule.style_id, STYLE_ID);
    assert_eq!(rule.name, "My Style");
    assert_eq!(rule.version, 1);
    assert!(rule.configured_rules.is_some());
    assert!(rule
        .custom_instructions
        .expect("present on create")
        .is_empty());
}

#[tokio::test]
async fn list_style_rules_decodes_metadata_only() {
    let idx = fixtures();
    let (_s, client) = seed(&fixture(&idx, "style_rule_list")).await;
    let rules = client
        .list_style_rules(false)
        .await
        .expect("list must decode");
    assert_eq!(rules.len(), 1);
    assert_eq!(rules[0].style_id, STYLE_ID);
    // Non-detailed list omits configured_rules / custom_instructions.
    assert!(rules[0].configured_rules.is_none());
    assert!(rules[0].custom_instructions.is_none());
}

#[tokio::test]
async fn get_style_rule_decodes_configured_rules() {
    let idx = fixtures();
    let (_s, client) = seed(&fixture(&idx, "style_rule_get")).await;
    let rule = client
        .get_style_rule(STYLE_ID)
        .await
        .expect("get must decode");
    assert_eq!(rule.version, 17);
    let rules = rule
        .configured_rules
        .expect("detail carries configured_rules");
    assert!(rules.get("dates-and-times-v2").is_some());
}

#[tokio::test]
async fn rename_style_rule_patches_and_decodes() {
    let idx = fixtures();
    let (_s, client) = seed(&fixture(&idx, "style_rule_rename")).await;
    let rule = client
        .rename_style_rule(STYLE_ID, "Renamed Style")
        .await
        .expect("rename PATCH body must serialize exactly");
    assert_eq!(rule.name, "Renamed Style");
}

#[tokio::test]
async fn delete_style_rule_succeeds_on_204() {
    let idx = fixtures();
    let (_s, client) = seed(&fixture(&idx, "style_rule_delete")).await;
    client
        .delete_style_rule(STYLE_ID)
        .await
        .expect("204 must succeed");
}

#[tokio::test]
async fn replace_configured_rules_puts_and_decodes() {
    let idx = fixtures();
    let (_s, client) = seed(&fixture(&idx, "style_rule_replace_configured")).await;
    let rule = client
        .replace_configured_rules(
            STYLE_ID,
            json!({"punctuation-v2": {"quotation-mark-and-apostrophe": "use-curly-quotation-marks-and-apostrophes"}}),
        )
        .await
        .expect("PUT configured_rules body must serialize exactly");
    assert_eq!(rule.version, 3);
}

#[tokio::test]
async fn add_custom_instruction_posts_and_decodes() {
    let idx = fixtures();
    let (_s, client) = seed(&fixture(&idx, "custom_instruction_add")).await;
    let rule = client
        .add_custom_instruction(
            STYLE_ID,
            NewCustomInstruction {
                label: "Tone".to_string(),
                prompt: "Use a warm, professional tone.".to_string(),
                source_language: None,
            },
        )
        .await
        .expect("add custom-instruction body must serialize exactly (source_language omitted)");
    let instructions = rule.custom_instructions.expect("returns the updated list");
    assert_eq!(instructions.len(), 1);
    assert_eq!(instructions[0].id, INSTRUCTION_ID);
    assert_eq!(instructions[0].label, "Tone");
}

#[tokio::test]
async fn get_custom_instruction_decodes() {
    let idx = fixtures();
    let (_s, client) = seed(&fixture(&idx, "custom_instruction_get")).await;
    let instruction = client
        .get_custom_instruction(STYLE_ID, INSTRUCTION_ID)
        .await
        .expect("get must decode");
    assert_eq!(instruction.id, INSTRUCTION_ID);
    assert_eq!(instruction.source_language.as_deref(), Some("en"));
}

#[tokio::test]
async fn replace_custom_instruction_puts_and_decodes() {
    let idx = fixtures();
    let (_s, client) = seed(&fixture(&idx, "custom_instruction_replace")).await;
    let instruction = client
        .replace_custom_instruction(
            STYLE_ID,
            INSTRUCTION_ID,
            NewCustomInstruction {
                label: "Tone".to_string(),
                prompt: "Use a confident, concise tone.".to_string(),
                source_language: Some("en".to_string()),
            },
        )
        .await
        .expect("replace custom-instruction body must serialize exactly");
    assert_eq!(instruction.prompt, "Use a confident, concise tone.");
}

#[tokio::test]
async fn delete_custom_instruction_succeeds_on_204() {
    let idx = fixtures();
    let (_s, client) = seed(&fixture(&idx, "custom_instruction_delete")).await;
    client
        .delete_custom_instruction(STYLE_ID, INSTRUCTION_ID)
        .await
        .expect("204 must succeed");
}

#[tokio::test]
async fn list_translation_memories_decodes() {
    let idx = fixtures();
    let (_s, client) = seed(&fixture(&idx, "translation_memories_list")).await;
    let tms = client
        .list_translation_memories()
        .await
        .expect("TM list must decode");
    assert_eq!(tms.len(), 1);
    assert_eq!(
        tms[0].translation_memory_id,
        "a74d88fb-ed2a-4943-a664-a4512398b994"
    );
    assert_eq!(tms[0].source_language, "en");
    assert_eq!(tms[0].target_languages, vec!["de", "fr"]);
    assert_eq!(tms[0].segment_count, 1024);
}
