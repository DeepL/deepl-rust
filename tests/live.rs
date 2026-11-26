//! Live integration tests against the real DeepL API.
//!
//! Every test skips (passes) when `DEEPL_AUTH_KEY` is not set, so `cargo test`
//! stays hermetic in CI without a key. When the key is present they exercise the
//! full HTTP path — including Free/Pro auto-detection — and validate the shared
//! fixtures against the API's actual behavior. Each test that creates a remote
//! resource (e.g. a glossary) cleans it up before returning.
//!
//! When `DEEPL_SERVER_URL` is set and non-empty, the client targets that server
//! instead of the production endpoint picked from the key.

use deepl::{DeepLClient, DocStatus, EntriesFormat, GlossaryDictionary};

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
        "sdktest-rust-{year:04}{month:02}{day:02}{:02}{:02}-{rand}-{label}",
        rem / 3600,
        rem % 3600 / 60
    )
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
        .translate_text(["Hello, world!"], "DE")
        .send()
        .await
        .expect("live translation should succeed");

    assert_eq!(out.len(), 1);
    assert!(!out[0].text.is_empty());
    eprintln!("live EN->DE: {:?}", out[0].text);
}

#[tokio::test]
async fn live_document_round_trip_en_to_de() {
    let Some(client) = live_client() else { return };

    let input = std::env::temp_dir().join("deepl-live-doc-input.txt");
    let output = std::env::temp_dir().join("deepl-live-doc-output.txt");
    std::fs::write(&input, b"Hello, world! This is a small document.").unwrap();

    let status = client
        .translate_document_from_path(&input, &output, "DE")
        .await
        .expect("live document round trip (upload -> poll -> download) should succeed");

    assert_eq!(status.status, DocStatus::Done);
    let translated = std::fs::read_to_string(&output).expect("output file should exist");
    assert!(
        !translated.trim().is_empty(),
        "translated document is empty"
    );
    eprintln!("live doc EN->DE: {:?}", translated);

    let _ = std::fs::remove_file(&input);
    let _ = std::fs::remove_file(&output);
}

#[tokio::test]
async fn live_glossary_crud_en_de() {
    let Some(client) = live_client() else { return };

    let dictionary = GlossaryDictionary {
        source_lang: "en".to_string(),
        target_lang: "de".to_string(),
        entries: "Hello\tGuten Tag".to_string(),
        entries_format: EntriesFormat::Tsv,
    };

    // Create.
    let created = client
        .create_glossary(unique_name("glossary"), vec![dictionary])
        .await
        .expect("live glossary create should succeed");
    assert!(!created.glossary_id.is_empty());
    assert!(created.name.starts_with("sdktest-rust-"));
    eprintln!("live glossary created: {}", created.glossary_id);

    // Get + list see it, then delete it — wrapped so cleanup always runs.
    let result = async {
        let fetched = client.get_glossary(&created.glossary_id).await?;
        assert_eq!(fetched.glossary_id, created.glossary_id);

        let entries = client
            .get_glossary_entries(&created.glossary_id, "en", "de")
            .await?;
        assert!(entries.entries.contains("Hello"));

        let all = client.list_glossaries().await?;
        assert!(all.iter().any(|g| g.glossary_id == created.glossary_id));
        Ok::<(), deepl::Error>(())
    }
    .await;

    client
        .delete_glossary(&created.glossary_id)
        .await
        .expect("live glossary cleanup (delete) should succeed");

    result.expect("live glossary get/entries/list assertions should hold");
}

#[tokio::test]
async fn live_rephrase_text() {
    let Some(client) = live_client() else { return };

    let out = client
        .rephrase_text(["This is a sentence that could be written more clearly."])
        .send()
        .await
        .expect("live rephrase should succeed");

    assert_eq!(out.len(), 1);
    assert!(!out[0].text.is_empty());
    eprintln!("live rephrase: {:?}", out[0].text);
}
