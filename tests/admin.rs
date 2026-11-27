//! Offline Admin API tests: each call against wiremock with the exact outgoing
//! request declared, the parsed response, and the argument errors raised
//! before any request.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use chrono::{FixedOffset, NaiveDate, TimeZone};
use deepl::{
    AdminUsageGroupBy, CustomTagUsageAggregateBy, DeepLAdminClient, DeveloperKey,
    DeveloperKeyUsageLimitsUpdate, Error, LanguagePairUsageGroupBy, Sleeper,
};
use serde_json::{json, Value};
use wiremock::matchers::{body_json, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const KID: &str = "9e3c4b1a-27d8-4f0e-b6a5-1c2d3e4f5a6b";

fn client(server: &MockServer) -> DeepLAdminClient {
    DeepLAdminClient::builder("k")
        .server_url(server.uri())
        .build()
        .unwrap()
}

/// A developer key with every field set.
fn full_key() -> Value {
    json!({
        "key_id": KID,
        "label": "Production",
        "creation_time": "2025-07-08T08:15:29.362Z",
        "deactivated_time": "2025-07-09T08:15:29.362Z",
        "is_deactivated": true,
        "usage_limits": {
            "characters": 5000,
            "speech_to_text_milliseconds": null,
            "speech_to_speech_milliseconds": 0
        }
    })
}

/// A developer key without any optional field.
fn minimal_key() -> Value {
    json!({ "key_id": KID, "is_deactivated": false })
}

fn key_object(id: &str) -> DeveloperKey {
    let mut value = minimal_key();
    value["key_id"] = json!(id);
    serde_json::from_value(value).unwrap()
}

/// Mount one mock for the exact request and return the client.
async fn expect(
    verb: &str,
    url_path: &str,
    body: Option<Value>,
    response: Value,
) -> (MockServer, DeepLAdminClient) {
    let server = MockServer::start().await;
    let mut mock = Mock::given(method(verb))
        .and(path(url_path))
        .and(header("Authorization", "DeepL-Auth-Key k"));
    if let Some(body) = body {
        mock = mock.and(body_json(body));
    }
    mock.respond_with(ResponseTemplate::new(200).set_body_json(response))
        .expect(1)
        .mount(&server)
        .await;
    let client = client(&server);
    (server, client)
}

async fn query(server: &MockServer) -> Option<String> {
    let requests = server.received_requests().await.unwrap();
    requests[0].url.query().map(str::to_string)
}

async fn no_requests(server: &MockServer) {
    assert!(server.received_requests().await.unwrap().is_empty());
}

fn time(value: Option<chrono::DateTime<chrono::Utc>>) -> Option<String> {
    value.map(|t| t.to_rfc3339())
}

#[test]
fn the_default_server_ignores_the_free_key_suffix() {
    let admin = DeepLAdminClient::new("admin-key:fx").unwrap();
    assert!(format!("{admin:?}").contains("https://api.deepl.com"));
    assert!(!format!("{admin:?}").contains("api-free"));
}

#[test]
fn an_empty_admin_key_is_an_argument_error() {
    let err = DeepLAdminClient::new(" \n").unwrap_err();
    assert!(matches!(&err, Error::Argument(m) if m.contains("admin_key")));
}

#[tokio::test]
async fn create_without_label_sends_an_empty_body_and_parses_every_field() {
    let (_s, client) = expect(
        "POST",
        "/v2/admin/developer-keys",
        Some(json!({})),
        full_key(),
    )
    .await;
    let key = client.create_developer_key().send().await.unwrap();
    assert_eq!(key.key_id, KID);
    assert_eq!(key.label.as_deref(), Some("Production"));
    assert_eq!(
        time(key.creation_time).as_deref(),
        Some("2025-07-08T08:15:29.362+00:00")
    );
    assert_eq!(
        time(key.deactivated_time).as_deref(),
        Some("2025-07-09T08:15:29.362+00:00")
    );
    assert!(key.is_deactivated);
    let limits = key.usage_limits.unwrap();
    assert_eq!(limits.characters, Some(5000));
    assert_eq!(limits.speech_to_text_milliseconds, None);
    assert_eq!(limits.speech_to_speech_milliseconds, Some(0));
}

#[tokio::test]
async fn create_sends_the_label_and_extra_parameters() {
    let (_s, client) = expect(
        "POST",
        "/v2/admin/developer-keys",
        Some(json!({"label": "Production", "extra": null})),
        minimal_key(),
    )
    .await;
    let key = client
        .create_developer_key()
        .label("Production")
        .extra_body_parameters([("extra", Value::Null)])
        .send()
        .await
        .unwrap();
    assert_eq!(key.key_id, KID);
}

struct NoWait;

impl Sleeper for NoWait {
    fn sleep(&self, _: Duration) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        Box::pin(async {})
    }
}

#[tokio::test]
async fn create_retries_429_but_not_5xx() {
    for (status, expected, should_retry) in [(429, 3, true), (503, 1, false)] {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v2/admin/developer-keys"))
            .respond_with(ResponseTemplate::new(status))
            .mount(&server)
            .await;
        let client = DeepLAdminClient::builder("k")
            .server_url(server.uri())
            .sleeper(Arc::new(NoWait))
            .max_retries(2)
            .build()
            .unwrap();
        let err = client.create_developer_key().send().await.unwrap_err();
        let requests = server.received_requests().await.unwrap().len();
        assert_eq!(requests, expected, "HTTP {status}");
        assert_eq!(err.status(), Some(status), "HTTP {status}");
        assert_eq!(err.should_retry(), should_retry, "HTTP {status}");
    }
}

#[tokio::test]
async fn developer_key_updates_retry_5xx() {
    // Unlike create, these PUTs are safe to repeat after the server got them.
    for action in ["deactivate", "label", "limits"] {
        let server = MockServer::start().await;
        Mock::given(method("PUT"))
            .and(path(format!("/v2/admin/developer-keys/{action}")))
            .respond_with(ResponseTemplate::new(503))
            .mount(&server)
            .await;
        let client = DeepLAdminClient::builder("k")
            .server_url(server.uri())
            .sleeper(Arc::new(NoWait))
            .max_retries(2)
            .build()
            .unwrap();
        let err = match action {
            "deactivate" => client.deactivate_developer_key(KID).send().await,
            "label" => client.rename_developer_key(KID, "Staging").send().await,
            _ => {
                let limits = DeveloperKeyUsageLimitsUpdate::new().characters(Some(1));
                client
                    .set_developer_key_usage_limits(KID, limits)
                    .send()
                    .await
            }
        }
        .unwrap_err();
        let requests = server.received_requests().await.unwrap().len();
        assert_eq!(requests, 3, "{action}");
        assert!(err.should_retry(), "{action}");
    }
}

#[tokio::test]
async fn list_parses_keys_with_absent_optional_fields_as_none() {
    let (server, client) = expect(
        "GET",
        "/v2/admin/developer-keys",
        None,
        json!([full_key(), minimal_key()]),
    )
    .await;
    let keys = client.list_developer_keys().await.unwrap();
    assert_eq!(query(&server).await, None);
    assert_eq!(keys.len(), 2);
    assert_eq!(keys[0].label.as_deref(), Some("Production"));
    let minimal = &keys[1];
    assert_eq!(minimal.key_id, KID);
    assert_eq!(minimal.label, None);
    assert_eq!(minimal.creation_time, None);
    assert_eq!(minimal.deactivated_time, None);
    assert!(!minimal.is_deactivated);
    assert_eq!(minimal.usage_limits, None);
}

#[tokio::test]
async fn deactivate_sends_the_key_id_of_an_id_or_a_key() {
    for by_object in [false, true] {
        let (_s, client) = expect(
            "PUT",
            "/v2/admin/developer-keys/deactivate",
            Some(json!({"key_id": KID, "extra": 1})),
            full_key(),
        )
        .await;
        let request = if by_object {
            client.deactivate_developer_key(&key_object(KID))
        } else {
            client.deactivate_developer_key(KID)
        };
        let key = request
            .extra_body_parameters([("extra", json!(1))])
            .send()
            .await
            .unwrap();
        assert!(key.is_deactivated);
    }
}

#[tokio::test]
async fn rename_sends_the_key_id_and_label() {
    let (_s, client) = expect(
        "PUT",
        "/v2/admin/developer-keys/label",
        Some(json!({"key_id": KID, "label": "Staging", "extra": "x"})),
        full_key(),
    )
    .await;
    let key = client
        .rename_developer_key(&key_object(KID), "Staging")
        .extra_body_parameters([("extra", json!("x"))])
        .send()
        .await
        .unwrap();
    assert_eq!(key.key_id, KID);
}

#[tokio::test]
async fn set_limits_sends_only_the_given_limits_with_null_for_unlimited() {
    let (_s, client) = expect(
        "PUT",
        "/v2/admin/developer-keys/limits",
        Some(json!({
            "key_id": KID,
            "characters": 5000,
            "speech_to_text_milliseconds": null,
            "extra": true
        })),
        full_key(),
    )
    .await;
    let limits = DeveloperKeyUsageLimitsUpdate::new()
        .characters(Some(5000))
        .speech_to_text_milliseconds(None);
    let key = client
        .set_developer_key_usage_limits(KID, limits)
        .extra_body_parameters([("extra", json!(true))])
        .send()
        .await
        .unwrap();
    assert_eq!(key.usage_limits.unwrap().characters, Some(5000));
}

#[tokio::test]
async fn set_limits_without_limits_sends_the_key_id_only() {
    let (_s, client) = expect(
        "PUT",
        "/v2/admin/developer-keys/limits",
        Some(json!({"key_id": KID, "speech_to_speech_milliseconds": 0})),
        minimal_key(),
    )
    .await;
    let limits = DeveloperKeyUsageLimitsUpdate::new().speech_to_speech_milliseconds(Some(0));
    client
        .set_developer_key_usage_limits(KID, limits)
        .send()
        .await
        .unwrap();
}

#[tokio::test]
async fn an_empty_key_id_is_an_argument_error_without_a_request() {
    let server = MockServer::start().await;
    let client = client(&server);
    for key in [deepl::DeveloperKeyRef::from(""), (&key_object("")).into()] {
        let results = [
            client.deactivate_developer_key(key.clone()).send().await,
            client.rename_developer_key(key.clone(), "l").send().await,
            client
                .set_developer_key_usage_limits(key.clone(), DeveloperKeyUsageLimitsUpdate::new())
                .send()
                .await,
        ];
        for result in results {
            assert!(matches!(result, Err(Error::Argument(_))), "{result:?}");
        }
    }
    no_requests(&server).await;
}

fn breakdown(total: u64) -> Value {
    json!({
        "total_characters": total,
        "text_translation_characters": 4892,
        "document_translation_characters": 0,
        "text_improvement_characters": 4727,
        "speech_to_text_minutes": 107.46,
        "speech_to_speech_minutes": 1.5
    })
}

/// A usage breakdown without the optional `speech_to_speech_minutes`.
fn breakdown_without_speech_to_speech() -> Value {
    let mut value = breakdown(9619);
    value
        .as_object_mut()
        .unwrap()
        .remove("speech_to_speech_minutes");
    value
}

#[tokio::test]
async fn usage_analytics_sends_the_dates_and_parses_the_report() {
    let (server, client) = expect(
        "GET",
        "/v2/admin/analytics",
        None,
        json!({"usage_report": {
            "total_usage": breakdown(9619),
            "start_date": "2025-09-29T00:00:00",
            "end_date": "2025-10-01T00:00:00",
            // The API echoes key_and_day as keyAndDay.
            "group_by": "keyAndDay",
            "key_and_day_usages": [{
                "api_key": "db96****cb2c",
                "api_key_label": "Prod",
                "usage_date": "2025-09-29T00:00:00Z",
                "usage": breakdown(10)
            }, {
                "api_key": "ab12****cd34",
                "usage": breakdown_without_speech_to_speech()
            }]
        }}),
    )
    .await;
    let report = client
        .get_usage_analytics("2025-09-29", "2025-10-01")
        .group_by(AdminUsageGroupBy::KeyAndDay)
        .send()
        .await
        .unwrap();
    assert_eq!(
        query(&server).await.as_deref(),
        Some("start_date=2025-09-29&end_date=2025-10-01&group_by=key_and_day")
    );
    let total = report.total_usage.unwrap();
    assert_eq!(total.total_characters, 9619);
    assert_eq!(total.text_translation_characters, 4892);
    assert_eq!(total.document_translation_characters, 0);
    assert_eq!(total.text_improvement_characters, 4727);
    assert_eq!(total.speech_to_text_minutes, 107.46);
    assert_eq!(total.speech_to_speech_minutes, Some(1.5));
    assert_eq!(
        time(report.start_date).as_deref(),
        Some("2025-09-29T00:00:00+00:00")
    );
    assert_eq!(
        time(report.end_date).as_deref(),
        Some("2025-10-01T00:00:00+00:00")
    );
    assert_eq!(report.group_by, Some(AdminUsageGroupBy::KeyAndDay));
    assert!(report.key_usages.is_empty());
    let [day, other] = &report.key_and_day_usages[..] else {
        panic!("expected two entries");
    };
    assert_eq!(day.api_key, "db96****cb2c");
    assert_eq!(day.api_key_label.as_deref(), Some("Prod"));
    assert_eq!(
        time(day.usage_date).as_deref(),
        Some("2025-09-29T00:00:00+00:00")
    );
    assert_eq!(day.usage.total_characters, 10);
    assert_eq!(other.api_key_label, None);
    assert_eq!(other.usage_date, None);
    assert_eq!(other.usage.speech_to_speech_minutes, None);
}

#[tokio::test]
async fn usage_analytics_without_group_by_reads_absent_fields_as_none() {
    let (server, client) = expect(
        "GET",
        "/v2/admin/analytics",
        None,
        json!({"usage_report": {"group_by": "per_region", "key_usages": [{
            "api_key": "db96****cb2c", "usage": breakdown(1)
        }]}}),
    )
    .await;
    let report = client
        .get_usage_analytics("2025-09-29", "2025-10-01")
        .send()
        .await
        .unwrap();
    assert_eq!(
        query(&server).await.as_deref(),
        Some("start_date=2025-09-29&end_date=2025-10-01")
    );
    assert_eq!(report.total_usage, None);
    assert_eq!(report.start_date, None);
    assert_eq!(report.end_date, None);
    assert_eq!(
        report.group_by,
        Some(AdminUsageGroupBy::Other("per_region".to_string()))
    );
    assert_eq!(report.key_usages.len(), 1);
    assert!(report.key_and_day_usages.is_empty());
}

#[tokio::test]
async fn dates_are_sent_as_their_utc_day() {
    let (server, client) = expect(
        "GET",
        "/v2/admin/analytics",
        None,
        json!({"usage_report": {}}),
    )
    .await;
    // Local midnight in UTC+2 is still the previous day in UTC.
    let start = FixedOffset::east_opt(2 * 3600)
        .unwrap()
        .with_ymd_and_hms(2026, 10, 20, 0, 0, 0)
        .unwrap();
    let end = NaiveDate::from_ymd_opt(2026, 10, 31).unwrap();
    client.get_usage_analytics(start, end).send().await.unwrap();
    assert_eq!(
        query(&server).await.as_deref(),
        Some("start_date=2026-10-19&end_date=2026-10-31")
    );
}

#[tokio::test]
async fn naive_date_times_are_sent_as_their_day() {
    let (server, client) = expect(
        "GET",
        "/v2/admin/analytics",
        None,
        json!({"usage_report": {}}),
    )
    .await;
    let start = NaiveDate::from_ymd_opt(2026, 10, 20)
        .unwrap()
        .and_hms_opt(23, 59, 59)
        .unwrap();
    let end = NaiveDate::from_ymd_opt(2026, 10, 31)
        .unwrap()
        .and_hms_opt(0, 0, 0)
        .unwrap();
    client.get_usage_analytics(start, end).send().await.unwrap();
    assert_eq!(
        query(&server).await.as_deref(),
        Some("start_date=2026-10-20&end_date=2026-10-31")
    );
}

#[tokio::test]
async fn a_date_string_that_is_not_yyyy_mm_dd_is_an_argument_error_without_a_request() {
    let server = MockServer::start().await;
    let client = client(&server);
    for bad in [
        "2026-1-5",
        "2026-02-30",
        "20261005",
        "2026-10-05T00:00:00",
        "",
    ] {
        let results = [
            client
                .get_usage_analytics(bad, "2026-10-31")
                .send()
                .await
                .map(|_| ()),
            client
                .get_custom_tag_usage_analytics("2026-10-01", bad)
                .send()
                .await
                .map(|_| ()),
            client
                .get_language_pair_usage_analytics(bad, bad)
                .send()
                .await
                .map(|_| ()),
        ];
        for result in results {
            assert!(
                matches!(result, Err(Error::Argument(_))),
                "{bad:?}: {result:?}"
            );
        }
    }
    no_requests(&server).await;
}

#[tokio::test]
async fn custom_tag_usage_analytics_sends_aggregate_by_and_page() {
    let (server, client) = expect(
        "GET",
        "/v2/admin/analytics/custom-tags",
        None,
        json!({"custom_tag_usage_report": {
            "aggregate_by": "day",
            "start_date": "2026-05-03T00:00:00",
            "end_date": "2026-05-05T00:00:00",
            "next_page": 3,
            "usage": [{
                "custom_tag": "campaign-a",
                "usage_date": "2026-05-04T00:00:00Z",
                "breakdown": {
                    "total_characters": 30,
                    "text_translation_characters": 20,
                    "text_improvement_characters": 10,
                    "speech_to_text_minutes": 0.5,
                    "speech_to_speech_minutes": 0.25
                }
            }]
        }}),
    )
    .await;
    let report = client
        .get_custom_tag_usage_analytics("2026-05-03", "2026-05-05")
        .aggregate_by(CustomTagUsageAggregateBy::Day)
        .page(2)
        .send()
        .await
        .unwrap();
    assert_eq!(
        query(&server).await.as_deref(),
        Some("start_date=2026-05-03&end_date=2026-05-05&aggregate_by=day&page=2")
    );
    assert_eq!(report.aggregate_by, Some(CustomTagUsageAggregateBy::Day));
    assert_eq!(
        time(report.start_date).as_deref(),
        Some("2026-05-03T00:00:00+00:00")
    );
    assert_eq!(
        time(report.end_date).as_deref(),
        Some("2026-05-05T00:00:00+00:00")
    );
    assert_eq!(report.next_page, Some(3));
    let usage = &report.usage[0];
    assert_eq!(usage.custom_tag, "campaign-a");
    assert_eq!(
        time(usage.usage_date).as_deref(),
        Some("2026-05-04T00:00:00+00:00")
    );
    assert_eq!(usage.breakdown.total_characters, 30);
    assert_eq!(usage.breakdown.text_translation_characters, 20);
    assert_eq!(usage.breakdown.text_improvement_characters, 10);
    assert_eq!(usage.breakdown.speech_to_text_minutes, 0.5);
    assert_eq!(usage.breakdown.speech_to_speech_minutes, Some(0.25));
}

#[tokio::test]
async fn custom_tag_usage_analytics_reads_absent_fields_as_none() {
    let (server, client) = expect(
        "GET",
        "/v2/admin/analytics/custom-tags",
        None,
        json!({"custom_tag_usage_report": {"next_page": null, "usage": [{
            "custom_tag": "t",
            "breakdown": {
                "total_characters": 1,
                "text_translation_characters": 1,
                "text_improvement_characters": 0,
                "speech_to_text_minutes": 0
            }
        }]}}),
    )
    .await;
    let report = client
        .get_custom_tag_usage_analytics("2026-05-03", "2026-05-05")
        .send()
        .await
        .unwrap();
    assert_eq!(
        query(&server).await.as_deref(),
        Some("start_date=2026-05-03&end_date=2026-05-05")
    );
    assert_eq!(report.aggregate_by, None);
    assert_eq!(report.start_date, None);
    assert_eq!(report.next_page, None);
    assert_eq!(report.usage[0].usage_date, None);
    assert_eq!(report.usage[0].breakdown.speech_to_speech_minutes, None);
}

#[tokio::test]
async fn language_pair_usage_analytics_sends_every_parameter_and_parses_the_report() {
    let (server, client) = expect(
        "GET",
        "/v2/admin/analytics/language-pairs",
        None,
        json!({"language_pair_usage_report": {
            "group_by": ["key"],
            "aggregate_by": "day",
            "start_date": "2026-10-01T00:00:00",
            "end_date": "2026-10-14T00:00:00",
            "next_page": 2,
            "language_pair_usages": [{
                "source_language": "en",
                "target_language": "ja",
                "api_key": "6909****92c8",
                "api_key_label": "Production key",
                "usage_date": "2026-10-02T00:00:00Z",
                "usage": breakdown(120400)
            }]
        }}),
    )
    .await;
    let report = client
        .get_language_pair_usage_analytics("2026-10-01", "2026-10-14")
        .group_by(LanguagePairUsageGroupBy::Key)
        .aggregate_by("day")
        .page(1)
        .send()
        .await
        .unwrap();
    assert_eq!(
        query(&server).await.as_deref(),
        Some("start_date=2026-10-01&end_date=2026-10-14&group_by=key&aggregate_by=day&page=1")
    );
    assert_eq!(report.group_by, [LanguagePairUsageGroupBy::Key]);
    assert_eq!(report.aggregate_by, Some(CustomTagUsageAggregateBy::Day));
    assert_eq!(
        time(report.start_date).as_deref(),
        Some("2026-10-01T00:00:00+00:00")
    );
    assert_eq!(
        time(report.end_date).as_deref(),
        Some("2026-10-14T00:00:00+00:00")
    );
    assert_eq!(report.next_page, Some(2));
    let usage = &report.language_pair_usages[0];
    assert_eq!(usage.source_language, "en");
    assert_eq!(usage.target_language, "ja");
    assert_eq!(usage.api_key.as_deref(), Some("6909****92c8"));
    assert_eq!(usage.api_key_label.as_deref(), Some("Production key"));
    assert_eq!(
        time(usage.usage_date).as_deref(),
        Some("2026-10-02T00:00:00+00:00")
    );
    assert_eq!(usage.usage.total_characters, 120400);
}

#[tokio::test]
async fn language_pair_usage_analytics_reads_absent_fields_as_none_or_empty() {
    let (server, client) = expect(
        "GET",
        "/v2/admin/analytics/language-pairs",
        None,
        json!({"language_pair_usage_report": {
            "next_page": null,
            "language_pair_usages": [{
                "source_language": "en",
                "target_language": "de",
                "usage": breakdown_without_speech_to_speech()
            }]
        }}),
    )
    .await;
    let report = client
        .get_language_pair_usage_analytics("2026-10-01", "2026-10-14")
        .send()
        .await
        .unwrap();
    assert_eq!(
        query(&server).await.as_deref(),
        Some("start_date=2026-10-01&end_date=2026-10-14")
    );
    assert!(report.group_by.is_empty());
    assert_eq!(report.aggregate_by, None);
    assert_eq!(report.start_date, None);
    assert_eq!(report.end_date, None);
    assert_eq!(report.next_page, None);
    let usage = &report.language_pair_usages[0];
    assert_eq!(usage.api_key, None);
    assert_eq!(usage.api_key_label, None);
    assert_eq!(usage.usage_date, None);
    assert_eq!(usage.usage.speech_to_speech_minutes, None);
}
