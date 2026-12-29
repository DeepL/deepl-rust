//! Live integration tests against the real DeepL API.
//!
//! Every test skips (passes) when `DEEPL_AUTH_KEY` is not set, so `cargo test`
//! stays hermetic in CI without a key. When the key is present they exercise the
//! full HTTP path, including Free/Pro auto-detection, against the API. Each
//! test that creates a remote resource (e.g. a glossary) cleans it up before
//! returning.
//!
//! When `DEEPL_SERVER_URL` is set and non-empty, the client targets that server
//! instead of the production endpoint picked from the key.
//!
//! The Admin API tests use `DEEPL_ADMIN_KEY` and skip when it is not set.

use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, TimeDelta, Utc};

use deepl::{
    AdminUsageGroupBy, CustomTagUsageAggregateBy, DeepLAdminClient, DeepLClient,
    DeveloperKeyUsageLimitsUpdate, DocumentStatusCode, LanguageInclude, LanguagePairUsageGroupBy,
    LanguageResourceName, MultilingualGlossaryDictionaryEntries, SpokenTermsEntries,
};

/// Returns a live client, or `None` (with a skip notice) when no key is set.
fn live_client() -> Option<DeepLClient> {
    match std::env::var("DEEPL_AUTH_KEY") {
        Ok(k) if !k.is_empty() => match std::env::var("DEEPL_SERVER_URL") {
            Ok(url) if !url.is_empty() => Some(
                DeepLClient::builder(k)
                    .server_url(url)
                    .build()
                    .expect("live client should build"),
            ),
            _ => Some(DeepLClient::new(k).expect("live client should build")),
        },
        _ => {
            eprintln!("DEEPL_AUTH_KEY not set; skipping live test");
            None
        }
    }
}

/// Returns a live admin client from `DEEPL_ADMIN_KEY`, or `None` (with a skip
/// notice) when it is not set.
fn live_admin_client() -> Option<DeepLAdminClient> {
    match std::env::var("DEEPL_ADMIN_KEY") {
        Ok(k) if !k.is_empty() => match std::env::var("DEEPL_SERVER_URL") {
            Ok(url) if !url.is_empty() => Some(
                DeepLAdminClient::builder(k)
                    .server_url(url)
                    .build()
                    .expect("live admin client should build"),
            ),
            _ => Some(DeepLAdminClient::new(k).expect("live admin client should build")),
        },
        _ => {
            eprintln!("DEEPL_ADMIN_KEY not set; skipping live admin test");
            None
        }
    }
}

/// `sdktest-rust-<yyyymmddHHMM>-<rand6>-<label>`: names every resource a run
/// creates, so concurrent runs never touch each other's resources.
fn unique_name(label: &str) -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    let rand: String = (0..6)
        .map(|_| {
            let c = b"abcdefghijklmnopqrstuvwxyz0123456789"[fastrand::usize(..36)];
            c as char
        })
        .collect();
    format!(
        "{NAME_PREFIX}{year:04}{month:02}{day:02}{:02}{:02}-{rand}-{label}",
        rem / 3600,
        rem % 3600 / 60
    )
}

/// Prefix of the name of every resource this suite creates.
const NAME_PREFIX: &str = "sdktest-rust-";

/// Longest total wait for the account's quota of stored items to free up.
const QUOTA_RETRY_LIMIT: Duration = Duration::from_secs(180);

/// Creates a resource, retrying after a random 10 to 30 s while the API
/// answers HTTP 456 (quota exceeded), for at most `limit` of waiting; then
/// panics with the last error. All SDK pipelines share one test account with a
/// limit on the number of stored example documents and translation memories,
/// so overlapping runs can reach it briefly. Only errors after which nothing
/// was created are retried. `clean_up` runs once, before the first retry.
async fn retry_while_quota_exceeded<T, F, S>(
    mut create: impl FnMut() -> F,
    clean_up: impl Future<Output = ()>,
    limit: Duration,
    mut sleep: impl FnMut(Duration) -> S,
) -> Result<T, deepl::Error>
where
    F: Future<Output = Result<T, deepl::Error>>,
    S: Future<Output = ()>,
{
    let mut clean_up = Some(clean_up);
    let (mut attempts, mut waited) = (0, Duration::ZERO);
    loop {
        attempts += 1;
        let err = match create().await {
            Err(e) if is_quota_exceeded(&e) => e,
            other => return other,
        };
        let next = Duration::from_secs_f64(10.0 + 20.0 * fastrand::f64());
        if waited + next > limit {
            panic!(
                "the API still reported the quota as exceeded after {attempts} attempts \
                 over {} s: {err}",
                waited.as_secs()
            );
        }
        if let Some(clean_up) = clean_up.take() {
            clean_up.await;
        }
        sleep(next).await;
        waited += next;
    }
}

/// HTTP 456, directly or as the cause of an import that created no job.
fn is_quota_exceeded(err: &deepl::Error) -> bool {
    match err {
        deepl::Error::QuotaExceeded { .. } => true,
        deepl::Error::ExampleDocumentJob {
            job_id: None,
            source,
            ..
        }
        | deepl::Error::TranslationMemoryJob {
            job_id: None,
            source,
            ..
        } => matches!(**source, deepl::Error::QuotaExceeded { .. }),
        _ => false,
    }
}

/// Whether this suite left the resource behind: its name has the suite's
/// prefix and it is older than an hour, so no running test still uses it.
fn is_stale(name: &str, created: Option<DateTime<Utc>>, now: DateTime<Utc>) -> bool {
    name.starts_with(NAME_PREFIX) && created.is_some_and(|t| now - t > TimeDelta::hours(1))
}

/// Best effort: deletes the example documents [`is_stale`] selects.
async fn delete_stale_example_documents(client: &DeepLClient) {
    let now = DateTime::<Utc>::from(std::time::SystemTime::now());
    let mut stale = Vec::new();
    for page in 0..20 {
        match client
            .list_example_documents()
            .page(page)
            .page_size(100)
            .send()
            .await
        {
            Ok(documents) if documents.is_empty() => break,
            Ok(documents) => stale.extend(
                documents
                    .into_iter()
                    .filter(|d| is_stale(&d.name, Some(d.creation_time), now))
                    .map(|d| d.example_document_id),
            ),
            Err(e) => {
                eprintln!("stale example document cleanup: listing failed: {e}");
                break;
            }
        }
    }
    eprintln!("deleting {} stale example documents", stale.len());
    for id in stale {
        match client.delete_example_document(id).await {
            Ok(()) | Err(deepl::Error::NotFound { .. }) => {}
            Err(e) => eprintln!("stale example document cleanup failed: {e}"),
        }
    }
}

/// Best effort: deletes the translation memories [`is_stale`] selects.
async fn delete_stale_translation_memories(client: &DeepLClient) {
    let now = DateTime::<Utc>::from(std::time::SystemTime::now());
    let mut stale = Vec::new();
    for page in 0..20 {
        match client
            .list_translation_memories()
            .page(page)
            .page_size(100)
            .send()
            .await
        {
            Ok(memories) if memories.is_empty() => break,
            Ok(memories) => stale.extend(
                memories
                    .into_iter()
                    .filter(|m| is_stale(&m.name, m.creation_time, now))
                    .map(|m| m.translation_memory_id),
            ),
            Err(e) => {
                eprintln!("stale translation memory cleanup: listing failed: {e}");
                break;
            }
        }
    }
    eprintln!("deleting {} stale translation memories", stale.len());
    for id in stale {
        match client.delete_translation_memory(id).await {
            Ok(()) | Err(deepl::Error::NotFound { .. }) => {}
            Err(e) => eprintln!("stale translation memory cleanup failed: {e}"),
        }
    }
}

/// Offline checks of the quota retry: a mock server answers, nothing waits.
mod quota_retry {
    use super::*;
    use wiremock::matchers::path;
    use wiremock::{Mock, MockServer, ResponseTemplate};

    /// A client of a server that answers `status` to the first `times` usage
    /// requests and 200 after that.
    async fn server(status: u16, times: u64) -> (MockServer, DeepLClient) {
        let server = MockServer::start().await;
        Mock::given(path("/v2/usage"))
            .respond_with(
                ResponseTemplate::new(status).set_body_json(serde_json::json!({"message": "No"})),
            )
            .up_to_n_times(times)
            .mount(&server)
            .await;
        Mock::given(path("/v2/usage"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(
                    serde_json::json!({"character_count": 1, "character_limit": 100}),
                ),
            )
            .mount(&server)
            .await;
        let client = DeepLClient::builder("k")
            .server_url(server.uri())
            .build()
            .unwrap();
        (server, client)
    }

    async fn requests(server: &MockServer) -> usize {
        server.received_requests().await.unwrap().len()
    }

    #[tokio::test]
    async fn retries_until_the_quota_is_available() {
        let (server, client) = server(456, 3).await;
        let (mut delays, mut clean_ups) = (Vec::new(), Vec::new());
        let result = retry_while_quota_exceeded(
            || client.get_usage(),
            async { clean_ups.push(requests(&server).await) },
            QUOTA_RETRY_LIMIT,
            |d| {
                delays.push(d);
                std::future::ready(())
            },
        )
        .await;
        assert!(result.is_ok(), "{result:?}");
        assert_eq!(requests(&server).await, 4);
        assert_eq!(clean_ups, [1], "one clean-up, before the first retry");
        assert_eq!(delays.len(), 3);
        assert!(delays
            .iter()
            .all(|d| (10.0..=30.0).contains(&d.as_secs_f64())));
    }

    #[tokio::test]
    #[should_panic(expected = "still reported the quota as exceeded")]
    async fn fails_when_the_quota_stays_exceeded() {
        let (_server, client) = server(456, u64::MAX).await;
        let mut waited = Duration::ZERO;
        let _ = retry_while_quota_exceeded(
            || client.get_usage(),
            async {},
            QUOTA_RETRY_LIMIT,
            |d| {
                waited += d;
                assert!(waited <= QUOTA_RETRY_LIMIT, "waited {waited:?}");
                std::future::ready(())
            },
        )
        .await;
    }

    #[tokio::test]
    async fn does_not_retry_other_errors() {
        let (server, client) = server(403, 1).await;
        let mut cleaned = false;
        let result = retry_while_quota_exceeded(
            || client.get_usage(),
            async { cleaned = true },
            QUOTA_RETRY_LIMIT,
            |_| async { panic!("must not wait") },
        )
        .await;
        assert!(matches!(result, Err(deepl::Error::Authorization { .. })));
        assert_eq!(requests(&server).await, 1);
        assert!(!cleaned);
    }

    #[test]
    fn only_old_resources_of_this_suite_are_stale() {
        let now = DateTime::<Utc>::from(std::time::SystemTime::now());
        let ago = |minutes| Some(now - TimeDelta::minutes(minutes));
        let ours = "sdktest-rust-202612281054-abc123-exampleDocument";
        assert!(is_stale(ours, ago(61), now));
        assert!(!is_stale(ours, ago(59), now));
        assert!(!is_stale(ours, None, now));
        assert!(!is_stale(
            "sdktest-java-202612281054-abc123-x",
            ago(600),
            now
        ));
        assert!(!is_stale("customer document", ago(600), now));
    }
}

#[tokio::test]
async fn live_auth_error_keeps_the_api_message() {
    let Some(_) = live_client() else { return };
    let mut builder = DeepLClient::builder("invalid-key-for-sdk-test");
    if let Ok(url) = std::env::var("DEEPL_SERVER_URL") {
        if !url.is_empty() {
            builder = builder.server_url(url);
        }
    }
    let err = builder.build().unwrap().get_usage().await.unwrap_err();
    assert!(
        matches!(err, deepl::Error::Authorization { .. }),
        "expected an authorization error, got {err:?}"
    );
    assert!(!err.should_retry());
    eprintln!("live auth error: {err}");
}

#[tokio::test]
async fn live_translate_text_en_to_de() {
    let Some(client) = live_client() else { return };

    let out = client
        .translate_text("Hello, world!", "DE")
        .send()
        .await
        .expect("live translation should succeed");

    assert!(!out.text.is_empty());
    eprintln!("live EN->DE: {:?}", out.text);
}

#[tokio::test]
async fn live_language_resources_and_languages_for_resource() {
    let Some(client) = live_client() else { return };

    let resources = client
        .get_language_resources()
        .await
        .expect("language resources should parse");
    assert!(resources
        .iter()
        .any(|r| r.name == LanguageResourceName::TranslateText));

    let langs = client
        .get_languages_for_resource(LanguageResourceName::TranslateText)
        .include([LanguageInclude::Beta])
        .send()
        .await
        .expect("languages for a resource should parse");
    assert!(langs.iter().any(|l| l.usable_as_source));
    assert!(langs.iter().any(|l| l.usable_as_target));
    eprintln!(
        "live: {} resources, {} translate_text languages",
        resources.len(),
        langs.len()
    );
}

#[tokio::test]
async fn live_document_round_trip_en_to_de() {
    let Some(client) = live_client() else { return };

    let input = std::env::temp_dir().join("deepl-live-doc-input.txt");
    let output = std::env::temp_dir().join("deepl-live-doc-output.txt");
    std::fs::write(&input, b"Hello, world! This is a small document.").unwrap();

    let _ = std::fs::remove_file(&output);

    let status = client
        .translate_document(&input, &output, "DE")
        .send()
        .await
        .expect("live document round trip (upload -> wait -> download) should succeed");

    assert_eq!(status.status, DocumentStatusCode::Done);
    assert!(status.done());
    let translated = std::fs::read_to_string(&output).expect("output file should exist");
    assert!(
        !translated.trim().is_empty(),
        "translated document is empty"
    );
    eprintln!("live doc EN->DE: {:?}", translated);

    let _ = std::fs::remove_file(&input);
    let _ = std::fs::remove_file(&output);
}

/// One glossary resource flow: create, get, list, get entries, replace a
/// dictionary, delete. The other glossary methods send the same requests with
/// other parameters and are covered by the offline tests.
#[tokio::test]
async fn live_multilingual_glossary_flow() {
    let Some(client) = live_client() else { return };

    let created = client
        .create_multilingual_glossary(
            unique_name("glossary"),
            [MultilingualGlossaryDictionaryEntries::new(
                "en",
                "de",
                [("Hello", "Guten Tag")],
            )],
        )
        .send()
        .await
        .expect("live glossary create should succeed");
    eprintln!("live glossary created: {}", created.glossary_id);

    // The body runs in its own task, so a failed assertion or panic in it
    // still reaches the delete below.
    let (c, g) = (client.clone(), created.clone());
    let outcome = tokio::spawn(async move {
        let fetched = c.get_multilingual_glossary(&g).await.unwrap();
        assert_eq!(fetched.glossary_id, g.glossary_id);
        let all = c.list_multilingual_glossaries().await.unwrap();
        assert!(all.iter().any(|x| x.glossary_id == g.glossary_id));

        let entries = c
            .get_multilingual_glossary_dictionary_entries(&g, "en", "de")
            .await
            .unwrap();
        assert_eq!(entries.entries.get("Hello"), Some("Guten Tag"));

        let replaced = c
            .replace_multilingual_glossary_dictionary(
                &g,
                MultilingualGlossaryDictionaryEntries::new(
                    "en",
                    "de",
                    [("Thanks", "Danke"), ("Yes", "Ja")],
                ),
            )
            .send()
            .await
            .unwrap();
        assert_eq!(replaced.entry_count, 2);

        c.delete_multilingual_glossary(&g).await.unwrap();
    })
    .await;

    // Delete by ID on every exit; not found means the flow already deleted it.
    match client.delete_multilingual_glossary(&created).await {
        Ok(()) | Err(deepl::Error::NotFound { .. }) => {}
        Err(e) => eprintln!("live glossary cleanup failed: {e}"),
    }
    outcome.expect("live glossary flow assertions should hold");
}

/// One style profile flow: create with a linked style rule list, get, list,
/// update, delete.
#[tokio::test]
async fn live_style_profile_flow() {
    let Some(client) = live_client() else { return };

    let rule = client
        .create_style_rule(unique_name("styleProfileRule"), "de")
        .send()
        .await
        .expect("live style rule create should succeed");
    let created = client
        .create_style_profile(unique_name("styleProfile"))
        .description("Contract wording")
        .style_rule_ids([&rule])
        .send()
        .await;

    // The body runs in its own task, so a failed assertion or panic in it
    // still reaches the deletes below.
    let created_id = created.as_ref().ok().map(|p| p.style_profile_id.clone());
    let (c, r) = (client.clone(), rule.clone());
    let outcome = tokio::spawn(async move {
        let p = created.expect("live style profile create should succeed");
        eprintln!("live style profile created: {}", p.style_profile_id);
        assert_eq!(p.description.as_deref(), Some("Contract wording"));
        assert_eq!(p.style_rule_ids, [r.style_id.as_str()]);

        // A new style profile can be briefly invisible.
        let mut attempt = 0;
        let fetched = loop {
            match c.get_style_profile(&p).await {
                Err(deepl::Error::NotFound { .. }) if attempt < 9 => {
                    attempt += 1;
                    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                }
                other => break other.unwrap(),
            }
        };
        assert_eq!(fetched.style_profile_id, p.style_profile_id);
        assert_eq!(fetched.style_rule_ids, [r.style_id.as_str()]);

        let mut listed = false;
        for page in 0..20 {
            let profiles = c
                .list_style_profiles()
                .page(page)
                .page_size(100)
                .send()
                .await
                .unwrap();
            listed = profiles
                .iter()
                .any(|x| x.style_profile_id == p.style_profile_id);
            if listed || profiles.is_empty() {
                break;
            }
        }
        assert!(listed);

        let updated = c
            .update_style_profile(&p)
            .name(format!("{}-renamed", p.name))
            .description("")
            .industry("Legal")
            .style_rule_ids(Vec::<&str>::new())
            .send()
            .await
            .unwrap();
        assert_eq!(updated.name, format!("{}-renamed", p.name));
        assert_eq!(updated.description, None);
        assert_eq!(updated.industry.as_deref(), Some("Legal"));
        assert!(updated.style_rule_ids.is_empty());

        c.delete_style_profile(&p).await.unwrap();
        assert!(matches!(
            c.get_style_profile(&p).await,
            Err(deepl::Error::NotFound { .. })
        ));
    })
    .await;

    // Delete by ID on every exit; not found means the flow already deleted it.
    if let Some(id) = created_id {
        match client.delete_style_profile(id).await {
            Ok(()) | Err(deepl::Error::NotFound { .. }) => {}
            Err(e) => eprintln!("live style profile cleanup failed: {e}"),
        }
    }
    match client.delete_style_rule(&rule).await {
        Ok(()) | Err(deepl::Error::NotFound { .. }) => {}
        Err(e) => eprintln!("live style rule cleanup failed: {e}"),
    }
    outcome.expect("live style profile flow assertions should hold");
}

/// One spoken terms flow: create, get, list, update, get entries, replace a
/// term list, delete a term list, delete.
#[tokio::test]
async fn live_spoken_terms_flow() {
    let Some(client) = live_client() else { return };

    let created = client
        .create_spoken_terms(
            unique_name("spokenTerms"),
            [SpokenTermsEntries::new("en", ["DeepL", "webhook"])],
        )
        .send()
        .await
        .expect("live spoken terms create should succeed");
    eprintln!("live spoken terms created: {}", created.spoken_terms_id);

    // The body runs in its own task, so a failed assertion or panic in it
    // still reaches the delete below.
    let (c, st) = (client.clone(), created.clone());
    let outcome = tokio::spawn(async move {
        assert_eq!(st.term_lists.len(), 1);
        assert_eq!(st.term_lists[0].entry_count, 2);

        let fetched = c.get_spoken_terms(&st).await.unwrap();
        assert_eq!(fetched.spoken_terms_id, st.spoken_terms_id);
        let all = c.list_spoken_terms().await.unwrap();
        assert!(all.iter().any(|x| x.spoken_terms_id == st.spoken_terms_id));

        // The API takes at most one term list per create or update request.
        let updated = c
            .update_spoken_terms(&st)
            .name(format!("{}-renamed", st.name))
            .term_lists([SpokenTermsEntries::new("en", ["endpoint"])])
            .send()
            .await
            .unwrap();
        assert_eq!(updated.name, format!("{}-renamed", st.name));
        assert_eq!(updated.term_lists[0].entry_count, 3);

        let entries = c.get_spoken_terms_entries(&st, "en").await.unwrap();
        assert_eq!(entries.lang, "en");
        assert_eq!(entries.entries.len(), 3);
        assert!(entries.entries.iter().any(|t| t == "endpoint"));

        let replaced = c
            .replace_spoken_terms_list(&st, SpokenTermsEntries::new("en", ["API"]))
            .send()
            .await
            .unwrap();
        assert_eq!(replaced.lang, "en");
        assert_eq!(replaced.entry_count, 1);

        c.delete_spoken_terms_list(&st, "en").await.unwrap();
        let after = c.get_spoken_terms(&st).await.unwrap();
        assert!(after.term_lists.is_empty());

        c.delete_spoken_terms(&st).await.unwrap();
        assert!(matches!(
            c.get_spoken_terms(&st).await,
            Err(deepl::Error::NotFound { .. })
        ));
    })
    .await;

    // Delete by ID on every exit; not found means the flow already deleted it.
    match client.delete_spoken_terms(&created).await {
        Ok(()) | Err(deepl::Error::NotFound { .. }) => {}
        Err(e) => eprintln!("live spoken terms cleanup failed: {e}"),
    }
    outcome.expect("live spoken terms flow assertions should hold");
}

const EXAMPLE_TMX: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<tmx version=\"1.4\"><header creationtool=\"deepl-rust-tests\" creationtoolversion=\"1\" \
segtype=\"sentence\" o-tmf=\"plain\" adminlang=\"en\" srclang=\"en\" datatype=\"plaintext\"/>\
<body><tu><tuv xml:lang=\"en\"><seg>Segment number 1</seg></tuv>\
<tuv xml:lang=\"de\"><seg>Segment Nummer 1</seg></tuv></tu></body></tmx>\n";

/// The ID of the translation memory an import job created, polling the job
/// for up to 300 s; `None` if it fails, expires or does not finish in time.
async fn import_result_id(client: &DeepLClient, job_id: &str) -> Option<String> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(300);
    while std::time::Instant::now() < deadline {
        match client.get_translation_memory_job(job_id).await {
            Ok(job) if job.done() => {
                return job.result().and_then(|r| r.translation_memory_id.clone());
            }
            Ok(job) if !job.ok() => return None,
            Ok(_) => {}
            Err(e) => eprintln!("live translation memory cleanup: job poll failed: {e}"),
        }
        tokio::time::sleep(std::time::Duration::from_secs(5)).await;
    }
    eprintln!("live translation memory cleanup: import job {job_id} not done; may leak");
    None
}

/// One translation memory flow: import a TMX file (create the job, upload to
/// its pre-signed URL, wait), get, list, list segments, export (create the
/// job, wait, download), delete.
#[tokio::test]
async fn live_translation_memory_flow() {
    let Some(client) = live_client() else { return };
    let name = unique_name("translationMemory");
    let created_id = std::sync::Arc::new(std::sync::Mutex::new(None::<String>));
    let import_job_id = std::sync::Arc::new(std::sync::Mutex::new(None::<String>));
    let dir = std::env::temp_dir().join(&name);
    std::fs::create_dir_all(&dir).unwrap();

    let (c, id_slot, job_slot) = (client.clone(), created_id.clone(), import_job_id.clone());
    let files = dir.clone();
    let outcome = tokio::spawn(async move {
        let input = files.join("example.tmx");
        std::fs::write(&input, EXAMPLE_TMX).unwrap();
        let imported = retry_while_quota_exceeded(
            || {
                c.import_translation_memory_from_filepath(&input)
                    .display_name(&name)
                    .timeout(Duration::from_secs(300))
                    .send()
            },
            delete_stale_translation_memories(&c),
            QUOTA_RETRY_LIMIT,
            tokio::time::sleep,
        )
        .await;
        let job = match imported {
            Ok(job) => job,
            Err(deepl::Error::TranslationMemoryJob { job_id, source, .. }) => {
                *job_slot.lock().unwrap() = job_id;
                panic!("import failed: {source}");
            }
            Err(e) => panic!("import failed: {e}"),
        };
        eprintln!("live translation memory import job: {}", job.job_id);
        *job_slot.lock().unwrap() = Some(job.job_id.clone());
        assert_eq!(job.operation, "import");
        let id = job
            .result()
            .and_then(|r| r.translation_memory_id.clone())
            .expect("a completed import has the translation memory ID");
        *id_slot.lock().unwrap() = Some(id.clone());
        eprintln!("live translation memory created: {id}");

        // A new translation memory can be briefly invisible.
        let mut attempt = 0;
        let fetched = loop {
            match c.get_translation_memory(id.as_str()).await {
                Err(deepl::Error::NotFound { .. }) if attempt < 9 => {
                    attempt += 1;
                    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                }
                other => break other.unwrap(),
            }
        };
        assert_eq!(fetched.translation_memory_id, id);
        assert_eq!(fetched.name, name);

        let mut listed = false;
        for page in 0..20 {
            let memories = c
                .list_translation_memories()
                .page(page)
                .page_size(100)
                .send()
                .await
                .unwrap();
            if memories.is_empty() {
                break;
            }
            if memories.iter().any(|m| m.translation_memory_id == id) {
                listed = true;
                break;
            }
        }
        assert!(listed, "the new translation memory is listed");

        let segments = c
            .list_translation_memory_segments(&fetched)
            .page_size(10)
            .send()
            .await
            .unwrap();
        assert!(!segments.segments.is_empty());
        assert!(!segments.segments[0].source_segment_id.is_empty());

        let exported = c.create_translation_memory_export(&fetched).await.unwrap();
        assert_eq!(exported.translation_memory_id.as_deref(), Some(id.as_str()));
        let export_job = c
            .wait_until_translation_memory_job_done(exported.job_id.as_str())
            .timeout(std::time::Duration::from_secs(150))
            .send()
            .await
            .unwrap();
        assert_eq!(export_job.operation, "export");
        let downloaded = files.join("downloaded.tmx");
        c.download_translation_memory_export(&export_job, &downloaded)
            .await
            .unwrap();
        assert!(std::fs::metadata(&downloaded).unwrap().len() > 0);

        c.delete_translation_memory(&fetched).await.unwrap();
        assert!(matches!(
            c.get_translation_memory(&fetched).await,
            Err(deepl::Error::NotFound { .. })
        ));
    })
    .await;

    // Delete by ID on every exit; not found means the flow already deleted it.
    // If the flow stopped before the import job reported the ID, keep polling
    // the job (bounded) so a translation memory it still creates is deleted.
    let mut id = created_id.lock().unwrap().clone();
    let job_id = import_job_id.lock().unwrap().clone();
    if let (None, Some(job_id)) = (&id, job_id) {
        id = import_result_id(&client, &job_id).await;
    }
    if let Some(id) = id {
        match client.delete_translation_memory(id).await {
            Ok(()) | Err(deepl::Error::NotFound { .. }) => {}
            Err(e) => eprintln!("live translation memory cleanup failed: {e}"),
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
    outcome.expect("live translation memory flow assertions should hold");
}

const EXAMPLE_DOCUMENT_TEXT: &str = "Dear members,\n\nwelcome to our autumn newsletter. \
This season we are opening two new community gardens and we would love your help with \
planting, watering and sharing the harvest with our neighbours.\n";

/// The ID of the example document an import job created, polling the job for
/// up to 300 s; `None` if it fails, expires or does not finish in time.
async fn example_document_result_id(client: &DeepLClient, job_id: &str) -> Option<String> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(300);
    while std::time::Instant::now() < deadline {
        match client.get_example_document_job(job_id).await {
            Ok(job) if job.done() => {
                return job.result().and_then(|r| r.example_document_id.clone());
            }
            Ok(job) if !job.ok() => return None,
            Ok(_) => {}
            Err(e) => eprintln!("live example document cleanup: job poll failed: {e}"),
        }
        tokio::time::sleep(std::time::Duration::from_secs(5)).await;
    }
    eprintln!("live example document cleanup: import job {job_id} not done; may leak");
    None
}

/// One example document flow: import a text file (create the job, upload to
/// its pre-signed URL, wait), get, list, delete.
#[tokio::test]
async fn live_example_document_flow() {
    let Some(client) = live_client() else { return };
    let name = unique_name("exampleDocument");
    let created_id = std::sync::Arc::new(std::sync::Mutex::new(None::<String>));
    let import_job_id = std::sync::Arc::new(std::sync::Mutex::new(None::<String>));
    let dir = std::env::temp_dir().join(&name);
    std::fs::create_dir_all(&dir).unwrap();

    let (c, id_slot, job_slot) = (client.clone(), created_id.clone(), import_job_id.clone());
    let input = dir.join("newsletter.txt");
    let outcome = tokio::spawn(async move {
        std::fs::write(&input, EXAMPLE_DOCUMENT_TEXT).unwrap();
        let imported = retry_while_quota_exceeded(
            || {
                c.import_example_document_from_filepath(&input)
                    .display_name(&name)
                    .content_type("text/plain")
                    .timeout(Duration::from_secs(300))
                    .send()
            },
            delete_stale_example_documents(&c),
            QUOTA_RETRY_LIMIT,
            tokio::time::sleep,
        )
        .await;
        let job = match imported {
            Ok(job) => job,
            Err(deepl::Error::ExampleDocumentJob { job_id, source, .. }) => {
                *job_slot.lock().unwrap() = job_id;
                panic!("import failed: {source}");
            }
            Err(e) => panic!("import failed: {e}"),
        };
        eprintln!("live example document import job: {}", job.job_id);
        *job_slot.lock().unwrap() = Some(job.job_id.clone());
        assert_eq!(job.operation, "import");
        assert_eq!(job.display_name.as_deref(), Some(name.as_str()));
        let id = job
            .result()
            .and_then(|r| r.example_document_id.clone())
            .expect("a completed import has the example document ID");
        *id_slot.lock().unwrap() = Some(id.clone());
        eprintln!("live example document created: {id}");

        // A new example document can be briefly invisible.
        let mut attempt = 0;
        let fetched = loop {
            match c.get_example_document(id.as_str()).await {
                Err(deepl::Error::NotFound { .. }) if attempt < 9 => {
                    attempt += 1;
                    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                }
                other => break other.unwrap(),
            }
        };
        assert_eq!(fetched.example_document_id, id);
        assert_eq!(fetched.name, name);
        assert_eq!(fetched.source_language, "en");

        let mut listed = false;
        for page in 0..20 {
            let documents = c
                .list_example_documents()
                .page(page)
                .page_size(100)
                .send()
                .await
                .unwrap();
            if documents.is_empty() {
                break;
            }
            if documents.iter().any(|d| d.example_document_id == id) {
                listed = true;
                break;
            }
        }
        assert!(listed, "the new example document is listed");

        c.delete_example_document(&fetched).await.unwrap();
        assert!(matches!(
            c.get_example_document(&fetched).await,
            Err(deepl::Error::NotFound { .. })
        ));
    })
    .await;

    // Delete by ID on every exit; deleting a deleted document succeeds. If the
    // flow stopped before the import job reported the ID, keep polling the job
    // (bounded) so a document it still creates is deleted.
    let mut id = created_id.lock().unwrap().clone();
    let job_id = import_job_id.lock().unwrap().clone();
    if let (None, Some(job_id)) = (&id, job_id) {
        id = example_document_result_id(&client, &job_id).await;
    }
    if let Some(id) = id {
        match client.delete_example_document(id).await {
            Ok(()) | Err(deepl::Error::NotFound { .. }) => {}
            Err(e) => eprintln!("live example document cleanup failed: {e}"),
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
    outcome.expect("live example document flow assertions should hold");
}

#[tokio::test]
async fn live_write_rephrase_and_correct() {
    let Some(client) = live_client() else { return };

    let rephrased = client
        .rephrase_text("This is a sentence that could be written more clearly.")
        .send()
        .await
        .expect("live rephrase should succeed");
    assert!(!rephrased.text.is_empty());
    eprintln!("live rephrase: {rephrased:?}");

    let corrected = client
        .correct_texts(["This sentense has a mistake.", "And this one to."])
        .target_lang("en-US")
        .send()
        .await
        .expect("live correct should succeed");
    assert_eq!(corrected.len(), 2);
    eprintln!("live correct: {corrected:?}");
}

/// A minimal forward proxy for one test: answers CONNECT with 200 and relays
/// bytes. Returns its URL and the CONNECT targets it saw.
async fn forward_proxy() -> (String, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let targets = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = targets.clone();
    tokio::spawn(async move {
        while let Ok((mut client, _)) = listener.accept().await {
            let seen = seen.clone();
            tokio::spawn(async move {
                let mut head = Vec::new();
                let mut byte = [0u8; 1];
                while !head.ends_with(b"\r\n\r\n") {
                    if client.read(&mut byte).await.unwrap_or(0) == 0 {
                        return;
                    }
                    head.push(byte[0]);
                }
                let head = String::from_utf8_lossy(&head).into_owned();
                let mut parts = head.split_whitespace();
                if parts.next() != Some("CONNECT") {
                    return;
                }
                let target = parts.next().unwrap_or_default().to_string();
                seen.lock().unwrap().push(target.clone());
                let Ok(mut upstream) = tokio::net::TcpStream::connect(&target).await else {
                    return;
                };
                if client
                    .write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")
                    .await
                    .is_err()
                {
                    return;
                }
                let _ = tokio::io::copy_bidirectional(&mut client, &mut upstream).await;
            });
        }
    });
    (url, targets)
}

#[tokio::test]
async fn live_requests_go_through_the_proxy() {
    let Some(_) = live_client() else { return };
    let key = std::env::var("DEEPL_AUTH_KEY").unwrap();
    let server_url = match std::env::var("DEEPL_SERVER_URL") {
        Ok(url) if !url.is_empty() => url,
        _ if deepl::is_free_account_auth_key(&key) => "https://api-free.deepl.com".to_string(),
        _ => "https://api.deepl.com".to_string(),
    };
    let authority = server_url
        .trim_start_matches("https://")
        .split('/')
        .next()
        .unwrap()
        .to_string();
    let expected = if authority.contains(':') {
        authority
    } else {
        format!("{authority}:443")
    };

    let (proxy, targets) = forward_proxy().await;
    let client = DeepLClient::builder(key)
        .server_url(server_url)
        .proxy(proxy)
        .build()
        .expect("proxied client should build");
    let usage = client
        .get_usage()
        .await
        .expect("a request through the proxy should succeed");
    assert!(usage.character.is_some());
    assert_eq!(targets.lock().unwrap().first(), Some(&expected));
}

/// The three usage reports over the last week.
#[tokio::test]
async fn live_admin_usage_analytics() {
    let Some(admin) = live_admin_client() else {
        return;
    };
    let today = chrono::DateTime::<chrono::Utc>::from(std::time::SystemTime::now());
    let week_ago = today - chrono::Duration::days(7);

    let usage = admin
        .get_usage_analytics(week_ago, today)
        .group_by(AdminUsageGroupBy::KeyAndDay)
        .send()
        .await
        .expect("live usage analytics should succeed");
    assert_eq!(usage.group_by, Some(AdminUsageGroupBy::KeyAndDay));
    assert!(usage.total_usage.is_some());
    assert!(usage.start_date.is_some() && usage.end_date.is_some());

    let tags = admin
        .get_custom_tag_usage_analytics(week_ago, today)
        .aggregate_by(CustomTagUsageAggregateBy::Day)
        .send()
        .await
        .expect("live custom tag usage analytics should succeed");
    assert_eq!(tags.aggregate_by, Some(CustomTagUsageAggregateBy::Day));
    assert!(tags.start_date.is_some() && tags.end_date.is_some());

    let pairs = admin
        .get_language_pair_usage_analytics(week_ago, today)
        .group_by(LanguagePairUsageGroupBy::Key)
        .aggregate_by(CustomTagUsageAggregateBy::Day)
        .send()
        .await
        .expect("live language pair usage analytics should succeed");
    assert_eq!(pairs.aggregate_by, Some(CustomTagUsageAggregateBy::Day));
    assert!(pairs.start_date.is_some() && pairs.end_date.is_some());
}

/// One developer key flow: create, list, rename, set limits, deactivate.
/// Keys cannot be deleted; deactivating is the cleanup.
#[tokio::test]
async fn live_admin_developer_key_flow() {
    let Some(admin) = live_admin_client() else {
        return;
    };

    let created = admin
        .create_developer_key()
        .label(unique_name("developerKey"))
        .send()
        .await
        .expect("live developer key create should succeed");
    eprintln!("live developer key created: {}", created.key_id);

    let deactivated_by_flow = Arc::new(AtomicBool::new(false));
    let (a, k, flag) = (admin.clone(), created.clone(), deactivated_by_flow.clone());
    let outcome = tokio::spawn(async move {
        assert!(!k.is_deactivated);

        // A new key can be briefly missing from the list.
        let mut listed = false;
        for attempt in 0..5 {
            if attempt > 0 {
                tokio::time::sleep(std::time::Duration::from_secs(1)).await;
            }
            listed = a
                .list_developer_keys()
                .await
                .unwrap()
                .iter()
                .any(|x| x.key_id == k.key_id);
            if listed {
                break;
            }
        }
        assert!(listed);

        let label = unique_name("developerKeyRenamed");
        let renamed = a.rename_developer_key(&k, &label).send().await.unwrap();
        assert_eq!(renamed.label.as_deref(), Some(label.as_str()));

        let limits = DeveloperKeyUsageLimitsUpdate::new()
            .characters(Some(5000))
            .speech_to_text_milliseconds(None);
        let limited = a
            .set_developer_key_usage_limits(&k, limits)
            .send()
            .await
            .unwrap();
        let usage_limits = limited.usage_limits.expect("usage limits");
        assert_eq!(usage_limits.characters, Some(5000));
        assert_eq!(usage_limits.speech_to_text_milliseconds, None);

        let deactivated = a.deactivate_developer_key(&k).send().await.unwrap();
        flag.store(true, Ordering::SeqCst);
        assert!(deactivated.is_deactivated);
        assert!(deactivated.deactivated_time.is_some());
    })
    .await;

    // Deactivate on every exit the flow did not deactivate the key itself.
    if !deactivated_by_flow.load(Ordering::SeqCst) {
        if let Err(e) = admin.deactivate_developer_key(&created).send().await {
            eprintln!("live developer key cleanup failed: {e}");
        }
    }
    outcome.expect("live developer key flow assertions should hold");
}
