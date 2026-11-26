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

use deepl::{DeepLClient, DocumentStatusCode, MultilingualGlossaryDictionaryEntries};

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
        .translate_text("Hello, world!", "DE")
        .send()
        .await
        .expect("live translation should succeed");

    assert!(!out.text.is_empty());
    eprintln!("live EN->DE: {:?}", out.text);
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
    let from_csv = client
        .create_multilingual_glossary_from_csv(
            unique_name("glossaryCsv"),
            "en",
            "fr",
            "Hello,Bonjour\n",
        )
        .send()
        .await
        .expect("live glossary create from CSV should succeed");
    eprintln!(
        "live glossaries created: {} {}",
        created.glossary_id, from_csv.glossary_id
    );

    // Wrapped in a task so the deletes below run even if an assertion panics.
    let (c, g, g_csv) = (client.clone(), created.clone(), from_csv.clone());
    let outcome = tokio::spawn(async move {
        assert_eq!(g_csv.dictionaries[0].entry_count, 1);

        let fetched = c.get_multilingual_glossary(&g).await.unwrap();
        assert_eq!(fetched.glossary_id, g.glossary_id);
        let all = c.list_multilingual_glossaries().await.unwrap();
        assert!(all.iter().any(|x| x.glossary_id == g.glossary_id));

        let new_name = unique_name("glossaryRenamed");
        let renamed = c
            .update_multilingual_glossary_name(&g, new_name.clone())
            .send()
            .await
            .unwrap();
        assert_eq!(renamed.name, new_name);

        let merged = c
            .update_multilingual_glossary_dictionary(
                &g,
                MultilingualGlossaryDictionaryEntries::new("en", "de", [("Goodbye", "Tschüss")]),
            )
            .send()
            .await
            .unwrap();
        assert_eq!(merged.dictionaries[0].entry_count, 2);

        let updated = c
            .update_multilingual_glossary(&g)
            .dictionaries([MultilingualGlossaryDictionaryEntries::new(
                "de",
                "en",
                [("Hallo", "Hello")],
            )])
            .send()
            .await
            .unwrap();
        assert_eq!(updated.dictionaries.len(), 2);

        let with_csv = c
            .update_multilingual_glossary_dictionary_from_csv(&g, "en", "fr", "Hello,Bonjour")
            .send()
            .await
            .unwrap();
        assert_eq!(with_csv.dictionaries.len(), 3);

        let replaced = c
            .replace_multilingual_glossary_dictionary(
                &g,
                MultilingualGlossaryDictionaryEntries::new("en", "de", [("Thanks", "Danke")]),
            )
            .send()
            .await
            .unwrap();
        assert_eq!(replaced.entry_count, 1);

        let replaced_csv = c
            .replace_multilingual_glossary_dictionary_from_csv(&g, "en", "fr", "Yes,Oui\nNo,Non")
            .send()
            .await
            .unwrap();
        assert_eq!(replaced_csv.entry_count, 2);

        let entries = c
            .get_multilingual_glossary_dictionary_entries(&g, "en", "de")
            .await
            .unwrap();
        assert_eq!(entries.entries.get("Thanks"), Some("Danke"));

        c.delete_multilingual_glossary_dictionary(&g, "en", "fr")
            .await
            .unwrap();
        let after = c.get_multilingual_glossary(&g).await.unwrap();
        assert_eq!(after.dictionaries.len(), 2);
    })
    .await;

    let _ = client.delete_multilingual_glossary(&created).await;
    let _ = client.delete_multilingual_glossary(&from_csv).await;
    outcome.expect("live glossary flow assertions should hold");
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
