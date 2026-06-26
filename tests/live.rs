//! Live integration test against the real DeepL API.
//!
//! Skips (passes) when `DEEPL_API_KEY` is not set, so `cargo test` stays
//! hermetic in CI without a key. When the key is present it exercises the
//! full path including free/pro auto-detection.

use deepl::DeepL;

#[tokio::test]
async fn live_translate_text_en_to_de() {
    let key = match std::env::var("DEEPL_API_KEY") {
        Ok(k) if !k.is_empty() => k,
        _ => {
            eprintln!("DEEPL_API_KEY not set; skipping live test");
            return;
        }
    };

    let client = DeepL::new(key);
    let out = client
        .translate_text(["Hello, world!"], "DE")
        .send()
        .await
        .expect("live translation should succeed");

    assert_eq!(out.len(), 1);
    assert!(!out[0].text.is_empty());
    eprintln!("live EN->DE: {:?}", out[0].text);
}
