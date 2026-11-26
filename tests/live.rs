//! Live integration tests against the real DeepL API.
//!
//! Every test skips (passes) when `DEEPL_API_KEY` is not set, so `cargo test`
//! stays hermetic in CI without a key. When the key is present they exercise the
//! full HTTP path — including Free/Pro auto-detection — and validate the shared
//! fixtures against the API's actual behavior. Each test that creates a remote
//! resource (e.g. a glossary) cleans it up before returning.
//!
//! When `DEEPL_SERVER_URL` is set and non-empty, the client targets that server
//! instead of the production endpoint picked from the key.

use deepl::{DeepL, DocStatus, EntriesFormat, GlossaryDictionary};

/// Returns a live client, or `None` (with a skip notice) when no key is set.
fn live_client() -> Option<DeepL> {
    match std::env::var("DEEPL_API_KEY") {
        Ok(k) if !k.is_empty() => match std::env::var("DEEPL_SERVER_URL") {
            Ok(url) if !url.is_empty() => Some(
                DeepL::builder(k)
                    .server_url(url)
                    .build()
                    .expect("live client should build"),
            ),
            _ => Some(DeepL::new(k)),
        },
        _ => {
            eprintln!("DEEPL_API_KEY not set; skipping live test");
            None
        }
    }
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
        .create_glossary("deepl-rust live test glossary", vec![dictionary])
        .await
        .expect("live glossary create should succeed");
    assert!(!created.glossary_id.is_empty());
    assert_eq!(created.name, "deepl-rust live test glossary");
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
