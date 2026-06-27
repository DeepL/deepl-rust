//! Translate text, then list the available target languages.
//!
//! Run with your DeepL key in the environment:
//!
//! ```sh
//! DEEPL_API_KEY=your-key:fx cargo run --example translate
//! ```

use deepl::{DeepL, Formality};

#[tokio::main]
async fn main() -> Result<(), deepl::Error> {
    let key = std::env::var("DEEPL_API_KEY").expect("set DEEPL_API_KEY");
    let client = DeepL::new(key);

    let results = client
        .translate_text(["Hello, world!", "How are you?"], "DE")
        .formality(Formality::More)
        .send()
        .await?;
    for r in &results {
        println!("{} -> {}", r.detected_source_lang, r.text);
    }

    let targets = client.get_target_languages().await?;
    println!("\n{} target languages available", targets.len());

    Ok(())
}
