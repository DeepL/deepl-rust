//! Offline style rule tests: each call against wiremock with the exact
//! outgoing request declared, the parsed response, and the argument errors
//! raised before any request.

use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;

use deepl::{
    ConfiguredRules, CustomInstruction, CustomInstructionInput, DeepLClient, Error, StyleRuleInfo,
};
use serde_json::{json, Value};
use wiremock::matchers::{body_json, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const SID: &str = "dca2e053-8ae5-45e6-a741-2d3d4a2d5a8c";
const IID: &str = "68fae3da-4ea6-4fde-a6d1-bd4d2b2b1bb1";

fn client(server: &MockServer) -> DeepLClient {
    DeepLClient::builder("k")
        .server_url(server.uri())
        .build()
        .unwrap()
}

/// A style rule list as the API returns it without `detailed`.
fn rule_json(name: &str) -> Value {
    json!({
        "style_id": SID,
        "name": name,
        "creation_time": "2025-10-28T10:15:00.123Z",
        "updated_time": "2025-10-29T08:00:00Z",
        "language": "en",
        "version": 3
    })
}

fn detailed_json(name: &str) -> Value {
    let mut rule = rule_json(name);
    rule["configured_rules"] = json!({"dates_and_times": {"calendar_era": "use_bc_and_ad"}});
    rule["custom_instructions"] = json!([
        {"id": IID, "label": "Tone", "prompt": "Be formal", "source_language": "de"},
        {"id": "i2", "label": "Units", "prompt": "Use SI units"}
    ]);
    rule
}

fn instruction_json(source_language: Option<&str>) -> Value {
    let mut instruction = json!({"id": IID, "label": "Tone", "prompt": "Be formal"});
    if let Some(lang) = source_language {
        instruction["source_language"] = json!(lang);
    }
    instruction
}

fn configured(category: &str, rule: &str, option: &str) -> ConfiguredRules {
    BTreeMap::from([(
        category.to_string(),
        BTreeMap::from([(rule.to_string(), option.to_string())]),
    )])
}

fn info() -> StyleRuleInfo {
    serde_json::from_value(rule_json("My rules")).unwrap()
}

fn instruction() -> CustomInstruction {
    serde_json::from_value(instruction_json(None)).unwrap()
}

/// Mount one mock for the exact request and return the client.
async fn expect(
    verb: &str,
    url_path: &str,
    body: Option<Value>,
    status: u16,
    response: Option<Value>,
) -> (MockServer, DeepLClient) {
    let server = MockServer::start().await;
    let mut mock = Mock::given(method(verb))
        .and(path(url_path))
        .and(header("Authorization", "DeepL-Auth-Key k"));
    if let Some(body) = body {
        mock = mock.and(body_json(body));
    }
    let mut template = ResponseTemplate::new(status);
    if let Some(response) = response {
        template = template.set_body_json(response);
    }
    mock.respond_with(template).expect(1).mount(&server).await;
    let client = client(&server);
    (server, client)
}

async fn query(server: &MockServer) -> Option<String> {
    let requests = server.received_requests().await.unwrap();
    requests[0].url.query().map(str::to_string)
}

#[tokio::test]
async fn get_all_without_options_sends_no_query_and_parses_metadata() {
    let (server, client) = expect(
        "GET",
        "/v3/style_rules",
        None,
        200,
        Some(json!({"style_rules": [rule_json("My rules")]})),
    )
    .await;
    let rules = client.get_all_style_rules().send().await.unwrap();
    assert_eq!(query(&server).await, None);
    assert_eq!(rules.len(), 1);
    let rule = &rules[0];
    assert_eq!(rule.style_id, SID);
    assert_eq!(rule.name, "My rules");
    assert_eq!(rule.language, "en");
    assert_eq!(rule.version, 3);
    assert_eq!(
        rule.creation_time.to_rfc3339(),
        "2025-10-28T10:15:00.123+00:00"
    );
    assert_eq!(rule.updated_time.to_rfc3339(), "2025-10-29T08:00:00+00:00");
    assert!(rule.configured_rules.is_none());
    assert!(rule.custom_instructions.is_none());
}

#[tokio::test]
async fn get_all_sends_page_page_size_and_detailed() {
    let (server, client) = expect(
        "GET",
        "/v3/style_rules",
        None,
        200,
        Some(json!({"style_rules": [detailed_json("My rules")]})),
    )
    .await;
    let rules = client
        .get_all_style_rules()
        .page(2)
        .page_size(25)
        .detailed(true)
        .send()
        .await
        .unwrap();
    assert_eq!(
        query(&server).await.as_deref(),
        Some("page=2&page_size=25&detailed=true")
    );
    let rule = &rules[0];
    assert_eq!(
        rule.configured_rules,
        Some(configured(
            "dates_and_times",
            "calendar_era",
            "use_bc_and_ad"
        ))
    );
    let instructions = rule.custom_instructions.as_ref().unwrap();
    assert_eq!(instructions[0].id, IID);
    assert_eq!(instructions[0].label, "Tone");
    assert_eq!(instructions[0].prompt, "Be formal");
    assert_eq!(instructions[0].source_language.as_deref(), Some("de"));
    assert_eq!(instructions[1].source_language, None);
}

#[tokio::test]
async fn get_all_sends_detailed_false() {
    let (server, client) = expect(
        "GET",
        "/v3/style_rules",
        None,
        200,
        Some(json!({"style_rules": []})),
    )
    .await;
    client
        .get_all_style_rules()
        .detailed(false)
        .send()
        .await
        .unwrap();
    assert_eq!(query(&server).await.as_deref(), Some("detailed=false"));
}

#[tokio::test]
async fn create_sends_rules_instructions_and_extra_parameters() {
    let (_s, client) = expect(
        "POST",
        "/v3/style_rules",
        Some(json!({
            "name": "My rules",
            "language": "en",
            "configured_rules": {"dates_and_times": {"calendar_era": "use_bc_and_ad"}},
            "custom_instructions": [
                {"label": "Tone", "prompt": "Be formal", "source_language": "de"},
                {"label": "Units", "prompt": "Use SI units"}
            ],
            "extra": null
        })),
        200,
        Some(detailed_json("My rules")),
    )
    .await;
    let rule = client
        .create_style_rule("My rules", "en")
        .configured_rules(configured(
            "dates_and_times",
            "calendar_era",
            "use_bc_and_ad",
        ))
        .custom_instructions([
            CustomInstructionInput::new("Tone", "Be formal").source_language("de"),
            CustomInstructionInput::new("Units", "Use SI units"),
        ])
        .extra_body_parameters([("extra", Value::Null)])
        .send()
        .await
        .unwrap();
    assert_eq!(rule.style_id, SID);
    assert_eq!(rule.custom_instructions.unwrap().len(), 2);
}

#[tokio::test]
async fn create_without_options_sends_name_and_language_only() {
    let (_s, client) = expect(
        "POST",
        "/v3/style_rules",
        Some(json!({"name": "My rules", "language": "en"})),
        200,
        Some(rule_json("My rules")),
    )
    .await;
    client
        .create_style_rule("My rules", "en")
        .send()
        .await
        .unwrap();
}

#[tokio::test]
async fn get_accepts_the_style_rule_object() {
    let (_s, client) = expect(
        "GET",
        &format!("/v3/style_rules/{SID}"),
        None,
        200,
        Some(detailed_json("My rules")),
    )
    .await;
    let rule = client.get_style_rule(&info()).await.unwrap();
    assert!(rule.configured_rules.is_some());
}

#[tokio::test]
async fn update_name_patches_the_name_with_extra_parameters() {
    let (_s, client) = expect(
        "PATCH",
        &format!("/v3/style_rules/{SID}"),
        Some(json!({"name": "Renamed", "x": 1})),
        200,
        Some(rule_json("Renamed")),
    )
    .await;
    let rule = client
        .update_style_rule_name(SID, "Renamed")
        .extra_body_parameters([("x", json!(1))])
        .send()
        .await
        .unwrap();
    assert_eq!(rule.name, "Renamed");
}

#[tokio::test]
async fn update_configured_rules_puts_the_map_as_the_body() {
    let (_s, client) = expect(
        "PUT",
        &format!("/v3/style_rules/{SID}/configured_rules"),
        Some(json!({
            "punctuation": {"periods_in_academic_degrees": "do_not_use"},
            "x": 1
        })),
        200,
        Some(rule_json("My rules")),
    )
    .await;
    let rule = client
        .update_style_rule_configured_rules(
            &info(),
            configured("punctuation", "periods_in_academic_degrees", "do_not_use"),
        )
        .extra_body_parameters([("x", json!(1))])
        .send()
        .await
        .unwrap();
    assert_eq!(rule.version, 3);
}

#[tokio::test]
async fn delete_accepts_the_style_rule_object() {
    let (_s, client) = expect("DELETE", &format!("/v3/style_rules/{SID}"), None, 204, None).await;
    client.delete_style_rule(&info()).await.unwrap();
}

#[tokio::test]
async fn create_custom_instruction_posts_and_parses_the_instruction() {
    let (_s, client) = expect(
        "POST",
        &format!("/v3/style_rules/{SID}/custom_instructions"),
        Some(json!({"label": "Tone", "prompt": "Be formal", "source_language": "de", "x": 1})),
        201,
        Some(instruction_json(Some("de"))),
    )
    .await;
    let instruction = client
        .create_style_rule_custom_instruction(&info(), "Tone", "Be formal")
        .source_language("de")
        .extra_body_parameters([("x", json!(1))])
        .send()
        .await
        .unwrap();
    assert_eq!(instruction.id, IID);
    assert_eq!(instruction.label, "Tone");
    assert_eq!(instruction.prompt, "Be formal");
    assert_eq!(instruction.source_language.as_deref(), Some("de"));
}

#[tokio::test]
async fn create_custom_instruction_without_source_language_omits_it() {
    let (_s, client) = expect(
        "POST",
        &format!("/v3/style_rules/{SID}/custom_instructions"),
        Some(json!({"label": "Tone", "prompt": "Be formal"})),
        201,
        Some(instruction_json(None)),
    )
    .await;
    let instruction = client
        .create_style_rule_custom_instruction(SID, "Tone", "Be formal")
        .send()
        .await
        .unwrap();
    assert_eq!(instruction.source_language, None);
}

#[tokio::test]
async fn get_custom_instruction_accepts_the_objects() {
    let (_s, client) = expect(
        "GET",
        &format!("/v3/style_rules/{SID}/custom_instructions/{IID}"),
        None,
        200,
        Some(instruction_json(Some("de"))),
    )
    .await;
    let instruction = client
        .get_style_rule_custom_instruction(&info(), &instruction())
        .await
        .unwrap();
    assert_eq!(instruction.source_language.as_deref(), Some("de"));
}

#[tokio::test]
async fn update_custom_instruction_puts_label_prompt_and_source_language() {
    let (_s, client) = expect(
        "PUT",
        &format!("/v3/style_rules/{SID}/custom_instructions/{IID}"),
        Some(json!({"label": "Tone", "prompt": "Be brief", "source_language": "en", "x": 1})),
        200,
        Some(json!({"id": IID, "label": "Tone", "prompt": "Be brief", "source_language": "en"})),
    )
    .await;
    let instruction = client
        .update_style_rule_custom_instruction(SID, &instruction(), "Tone", "Be brief")
        .source_language("en")
        .extra_body_parameters([("x", json!(1))])
        .send()
        .await
        .unwrap();
    assert_eq!(instruction.prompt, "Be brief");
}

#[tokio::test]
async fn update_custom_instruction_without_source_language_omits_it() {
    let (_s, client) = expect(
        "PUT",
        &format!("/v3/style_rules/{SID}/custom_instructions/{IID}"),
        Some(json!({"label": "Tone", "prompt": "Be formal"})),
        200,
        Some(instruction_json(None)),
    )
    .await;
    client
        .update_style_rule_custom_instruction(SID, IID, "Tone", "Be formal")
        .send()
        .await
        .unwrap();
}

#[tokio::test]
async fn delete_custom_instruction_percent_encodes_the_ids() {
    let (_s, client) = expect(
        "DELETE",
        "/v3/style_rules/s%2F1%3F%20x/custom_instructions/i%2F2%3F%20y",
        None,
        204,
        None,
    )
    .await;
    client
        .delete_style_rule_custom_instruction("s/1? x", "i/2? y")
        .await
        .unwrap();
}

type Call<'a> = Pin<Box<dyn Future<Output = Result<(), Error>> + 'a>>;

fn call<'a, T>(f: impl Future<Output = Result<T, Error>> + 'a) -> Call<'a> {
    Box::pin(async move { f.await.map(|_| ()) })
}

#[tokio::test]
async fn invalid_arguments_fail_before_any_request() {
    let server = MockServer::start().await;
    Mock::given(wiremock::matchers::any())
        .respond_with(ResponseTemplate::new(400))
        .expect(0)
        .mount(&server)
        .await;
    let c = client(&server);
    let mut no_id = info();
    no_id.style_id = String::new();
    let mut no_instruction_id = instruction();
    no_instruction_id.id = String::new();
    let empty_lang = || CustomInstructionInput::new("l", "p").source_language("");

    let cases: Vec<(&str, Call<'_>)> = vec![
        // create_style_rule
        (
            "create: empty name",
            call(c.create_style_rule("", "en").send()),
        ),
        (
            "create: empty language",
            call(c.create_style_rule("n", "").send()),
        ),
        (
            "create: empty instruction source_language",
            call(
                c.create_style_rule("n", "en")
                    .custom_instructions([empty_lang()])
                    .send(),
            ),
        ),
        // get_style_rule
        ("get: empty id", call(c.get_style_rule(""))),
        ("get: object without id", call(c.get_style_rule(&no_id))),
        // update_style_rule_name
        (
            "update name: empty id",
            call(c.update_style_rule_name("", "n").send()),
        ),
        (
            "update name: object without id",
            call(c.update_style_rule_name(&no_id, "n").send()),
        ),
        (
            "update name: empty name",
            call(c.update_style_rule_name(SID, "").send()),
        ),
        // update_style_rule_configured_rules
        (
            "update rules: empty id",
            call(
                c.update_style_rule_configured_rules("", ConfiguredRules::new())
                    .send(),
            ),
        ),
        (
            "update rules: object without id",
            call(
                c.update_style_rule_configured_rules(&no_id, ConfiguredRules::new())
                    .send(),
            ),
        ),
        // delete_style_rule
        ("delete: empty id", call(c.delete_style_rule(""))),
        (
            "delete: object without id",
            call(c.delete_style_rule(&no_id)),
        ),
        // create_style_rule_custom_instruction
        (
            "create instruction: empty style rule id",
            call(c.create_style_rule_custom_instruction("", "l", "p").send()),
        ),
        (
            "create instruction: style rule object without id",
            call(
                c.create_style_rule_custom_instruction(&no_id, "l", "p")
                    .send(),
            ),
        ),
        (
            "create instruction: empty label",
            call(c.create_style_rule_custom_instruction(SID, "", "p").send()),
        ),
        (
            "create instruction: empty prompt",
            call(c.create_style_rule_custom_instruction(SID, "l", "").send()),
        ),
        (
            "create instruction: empty source_language",
            call(
                c.create_style_rule_custom_instruction(SID, "l", "p")
                    .source_language("")
                    .send(),
            ),
        ),
        // get_style_rule_custom_instruction
        (
            "get instruction: empty style rule id",
            call(c.get_style_rule_custom_instruction("", IID)),
        ),
        (
            "get instruction: style rule object without id",
            call(c.get_style_rule_custom_instruction(&no_id, IID)),
        ),
        (
            "get instruction: empty instruction id",
            call(c.get_style_rule_custom_instruction(SID, "")),
        ),
        (
            "get instruction: instruction object without id",
            call(c.get_style_rule_custom_instruction(SID, &no_instruction_id)),
        ),
        // update_style_rule_custom_instruction
        (
            "update instruction: empty style rule id",
            call(
                c.update_style_rule_custom_instruction("", IID, "l", "p")
                    .send(),
            ),
        ),
        (
            "update instruction: style rule object without id",
            call(
                c.update_style_rule_custom_instruction(&no_id, IID, "l", "p")
                    .send(),
            ),
        ),
        (
            "update instruction: empty instruction id",
            call(
                c.update_style_rule_custom_instruction(SID, "", "l", "p")
                    .send(),
            ),
        ),
        (
            "update instruction: instruction object without id",
            call(
                c.update_style_rule_custom_instruction(SID, &no_instruction_id, "l", "p")
                    .send(),
            ),
        ),
        (
            "update instruction: empty label",
            call(
                c.update_style_rule_custom_instruction(SID, IID, "", "p")
                    .send(),
            ),
        ),
        (
            "update instruction: empty prompt",
            call(
                c.update_style_rule_custom_instruction(SID, IID, "l", "")
                    .send(),
            ),
        ),
        (
            "update instruction: empty source_language",
            call(
                c.update_style_rule_custom_instruction(SID, IID, "l", "p")
                    .source_language("")
                    .send(),
            ),
        ),
        // delete_style_rule_custom_instruction
        (
            "delete instruction: empty style rule id",
            call(c.delete_style_rule_custom_instruction("", IID)),
        ),
        (
            "delete instruction: style rule object without id",
            call(c.delete_style_rule_custom_instruction(&no_id, IID)),
        ),
        (
            "delete instruction: empty instruction id",
            call(c.delete_style_rule_custom_instruction(SID, "")),
        ),
        (
            "delete instruction: instruction object without id",
            call(c.delete_style_rule_custom_instruction(SID, &no_instruction_id)),
        ),
    ];
    for (label, future) in cases {
        let err = future.await.expect_err(label);
        assert!(matches!(err, Error::Argument { .. }), "{label}: {err:?}");
    }
}
