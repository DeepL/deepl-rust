//! Offline tests for write/rephrase, style rule lists, and the translation-
//! memory listing — each exercised over the real HTTP path against wiremock,
//! with requests and responses defined inline in this file. A mock matches the
//! exact method/path/query/body, so a test passes only if the SDK serializes the
//! documented request precisely and decodes the typed response.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use deepl::{DeepLClient, NewCustomInstruction, Sleeper, WritingStyle, WritingTone};
use serde_json::{json, Value};
use wiremock::matchers::{body_json, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

/// Request/response pairs taken from the API reference examples.
fn fixtures() -> Value {
    serde_json::json!({
        "fixtures": [
            {
                "name": "custom_instruction_add",
                "kind": "json",
                "request": {
                    "method": "POST",
                    "path": "/v3/style_rules/0c15f568-3e1c-446b-8281-e75d9855698e/custom_instructions",
                    "body": {
                        "label": "Tone",
                        "prompt": "Use a warm, professional tone."
                    }
                },
                "response": {
                    "status": 200,
                    "body": {
                        "style_id": "0c15f568-3e1c-446b-8281-e75d9855698e",
                        "name": "My Style",
                        "language": "en",
                        "version": 4,
                        "creation_time": "2025-04-02T13:31:45.405Z",
                        "updated_time": "2025-10-14T10:17:34.129Z",
                        "configured_rules": {
                            "spelling-and-grammar-v2": {}
                        },
                        "custom_instructions": [
                            {
                                "id": "11111111-2222-3333-4444-555555555555",
                                "label": "Tone",
                                "prompt": "Use a warm, professional tone."
                            }
                        ]
                    }
                }
            },
            {
                "name": "custom_instruction_delete",
                "kind": "json",
                "request": {
                    "method": "DELETE",
                    "path": "/v3/style_rules/0c15f568-3e1c-446b-8281-e75d9855698e/custom_instructions/11111111-2222-3333-4444-555555555555"
                },
                "response": {
                    "status": 204
                }
            },
            {
                "name": "custom_instruction_get",
                "kind": "json",
                "request": {
                    "method": "GET",
                    "path": "/v3/style_rules/0c15f568-3e1c-446b-8281-e75d9855698e/custom_instructions/11111111-2222-3333-4444-555555555555"
                },
                "response": {
                    "status": 200,
                    "body": {
                        "id": "11111111-2222-3333-4444-555555555555",
                        "label": "Tone",
                        "prompt": "Use a warm, professional tone.",
                        "source_language": "en"
                    }
                }
            },
            {
                "name": "custom_instruction_replace",
                "kind": "json",
                "request": {
                    "method": "PUT",
                    "path": "/v3/style_rules/0c15f568-3e1c-446b-8281-e75d9855698e/custom_instructions/11111111-2222-3333-4444-555555555555",
                    "body": {
                        "label": "Tone",
                        "prompt": "Use a confident, concise tone.",
                        "source_language": "en"
                    }
                },
                "response": {
                    "status": 200,
                    "body": {
                        "id": "11111111-2222-3333-4444-555555555555",
                        "label": "Tone",
                        "prompt": "Use a confident, concise tone.",
                        "source_language": "en"
                    }
                }
            },
            {
                "name": "style_rule_create",
                "kind": "json",
                "request": {
                    "method": "POST",
                    "path": "/v3/style_rules",
                    "body": {
                        "name": "My Style",
                        "language": "en",
                        "configured_rules": {
                            "spelling-and-grammar-v2": {}
                        }
                    }
                },
                "response": {
                    "status": 201,
                    "body": {
                        "style_id": "0c15f568-3e1c-446b-8281-e75d9855698e",
                        "name": "My Style",
                        "language": "en",
                        "version": 1,
                        "creation_time": "2025-04-02T13:31:45.405Z",
                        "updated_time": "2025-04-02T13:31:45.405Z",
                        "configured_rules": {
                            "spelling-and-grammar-v2": {}
                        },
                        "custom_instructions": []
                    }
                }
            },
            {
                "name": "style_rule_delete",
                "kind": "json",
                "request": {
                    "method": "DELETE",
                    "path": "/v3/style_rules/0c15f568-3e1c-446b-8281-e75d9855698e"
                },
                "response": {
                    "status": 204
                }
            },
            {
                "name": "style_rule_get",
                "kind": "json",
                "request": {
                    "method": "GET",
                    "path": "/v3/style_rules/0c15f568-3e1c-446b-8281-e75d9855698e"
                },
                "response": {
                    "status": 200,
                    "body": {
                        "style_id": "0c15f568-3e1c-446b-8281-e75d9855698e",
                        "name": "My Style",
                        "language": "en",
                        "version": 17,
                        "creation_time": "2025-04-02T13:31:45.405Z",
                        "updated_time": "2025-10-14T10:17:34.129Z",
                        "configured_rules": {
                            "dates-and-times-v2": {
                                "time-format": "use-12-hour-clock-and-uppercase-am-or-pm-without-periods"
                            },
                            "spelling-and-grammar-v2": {}
                        },
                        "custom_instructions": []
                    }
                }
            },
            {
                "name": "style_rule_list",
                "kind": "json",
                "request": {
                    "method": "GET",
                    "path": "/v3/style_rules"
                },
                "response": {
                    "status": 200,
                    "body": {
                        "style_rules": [
                            {
                                "style_id": "0c15f568-3e1c-446b-8281-e75d9855698e",
                                "name": "My Style",
                                "language": "en",
                                "version": 1,
                                "creation_time": "2025-04-02T13:31:45.405Z",
                                "updated_time": "2025-04-02T13:31:45.405Z"
                            }
                        ]
                    }
                }
            },
            {
                "name": "style_rule_rename",
                "kind": "json",
                "request": {
                    "method": "PATCH",
                    "path": "/v3/style_rules/0c15f568-3e1c-446b-8281-e75d9855698e",
                    "body": {
                        "name": "Renamed Style"
                    }
                },
                "response": {
                    "status": 200,
                    "body": {
                        "style_id": "0c15f568-3e1c-446b-8281-e75d9855698e",
                        "name": "Renamed Style",
                        "language": "en",
                        "version": 2,
                        "creation_time": "2025-04-02T13:31:45.405Z",
                        "updated_time": "2025-10-14T10:17:34.129Z",
                        "configured_rules": {
                            "spelling-and-grammar-v2": {}
                        },
                        "custom_instructions": []
                    }
                }
            },
            {
                "name": "style_rule_replace_configured",
                "kind": "json",
                "request": {
                    "method": "PUT",
                    "path": "/v3/style_rules/0c15f568-3e1c-446b-8281-e75d9855698e/configured_rules",
                    "body": {
                        "configured_rules": {
                            "punctuation-v2": {
                                "quotation-mark-and-apostrophe": "use-curly-quotation-marks-and-apostrophes"
                            }
                        }
                    }
                },
                "response": {
                    "status": 200,
                    "body": {
                        "style_id": "0c15f568-3e1c-446b-8281-e75d9855698e",
                        "name": "My Style",
                        "language": "en",
                        "version": 3,
                        "creation_time": "2025-04-02T13:31:45.405Z",
                        "updated_time": "2025-10-14T10:17:34.129Z",
                        "configured_rules": {
                            "punctuation-v2": {
                                "quotation-mark-and-apostrophe": "use-curly-quotation-marks-and-apostrophes"
                            }
                        },
                        "custom_instructions": []
                    }
                }
            },
            {
                "name": "translation_memories_list",
                "kind": "json",
                "request": {
                    "method": "GET",
                    "path": "/v3/translation_memories"
                },
                "response": {
                    "status": 200,
                    "body": {
                        "translation_memories": [
                            {
                                "translation_memory_id": "a74d88fb-ed2a-4943-a664-a4512398b994",
                                "name": "My TM",
                                "source_language": "en",
                                "target_languages": [
                                    "de",
                                    "fr"
                                ],
                                "segment_count": 1024
                            }
                        ],
                        "total_count": 1
                    }
                }
            },
            {
                "name": "write_rephrase",
                "kind": "json",
                "request": {
                    "method": "POST",
                    "path": "/v2/write/rephrase",
                    "body": {
                        "text": [
                            "How are you?"
                        ],
                        "target_lang": "EN-US",
                        "writing_style": "business"
                    }
                },
                "response": {
                    "status": 200,
                    "body": {
                        "improvements": [
                            {
                                "detected_source_language": "EN",
                                "target_language": "EN-US",
                                "text": "How are you doing today?"
                            }
                        ]
                    }
                }
            }
        ]
    })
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
async fn seed(fx: &Value) -> (MockServer, DeepLClient) {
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

    let client = DeepLClient::builder("k:fx")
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
        serde_json::to_value(WritingTone::Diplomatic).unwrap(),
        Value::String("diplomatic".to_string())
    );
}

#[tokio::test]
async fn rephrase_enum_options_accept_any_string() {
    for (style, tone, body) in [
        (
            Some("poetic"),
            None,
            json!({"text": ["How are you?"], "writing_style": "poetic"}),
        ),
        (
            None,
            Some("sarcastic"),
            json!({"text": ["How are you?"], "tone": "sarcastic"}),
        ),
    ] {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v2/write/rephrase"))
            .and(body_json(body))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "improvements": [{"text": "How are you doing?", "detected_source_language": "EN", "target_language": "EN-US"}]
            })))
            .expect(1)
            .mount(&server)
            .await;
        let client = DeepLClient::builder("k:fx")
            .server_url(server.uri())
            .build()
            .unwrap();
        let mut req = client.rephrase_text(["How are you?"]);
        if let Some(style) = style {
            req = req.writing_style(style);
        }
        if let Some(tone) = tone {
            req = req.tone(tone);
        }
        req.send()
            .await
            .expect("unknown option values must be sent as given");
    }
    assert_eq!(WritingTone::from("friendly"), WritingTone::Friendly);
}

#[tokio::test]
async fn create_style_rule_serializes_and_decodes() {
    let idx = fixtures();
    let (_s, client) = seed(&fixture(&idx, "style_rule_create")).await;
    let rule = client
        .create_style_rule("My Style", "en")
        .configured_rules(json!({"spelling-and-grammar-v2": {}}))
        .send()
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

#[tokio::test]
async fn style_rule_and_instruction_ids_are_percent_encoded_in_paths() {
    let server = MockServer::start().await;
    Mock::given(method("DELETE"))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    let client = DeepLClient::builder("k")
        .server_url(server.uri())
        .build()
        .unwrap();

    client
        .delete_custom_instruction("s/1? x", "i/2? y")
        .await
        .unwrap();

    let reqs = server.received_requests().await.unwrap();
    assert_eq!(
        reqs[0].url.path(),
        "/v3/style_rules/s%2F1%3F%20x/custom_instructions/i%2F2%3F%20y"
    );
}
