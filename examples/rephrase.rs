//! Improve a piece of text with the write/rephrase API.
//!
//! ```sh
//! DEEPL_AUTH_KEY=your-key:fx cargo run --example rephrase
//! ```

use deepl::{DeepLClient, WritingStyle};

#[tokio::main]
async fn main() -> Result<(), deepl::Error> {
    let key = std::env::var("DEEPL_AUTH_KEY").expect("set DEEPL_AUTH_KEY");
    let client = DeepLClient::new(key)?;

    let improved = client
        .rephrase_text(["how are you"])
        .target_lang("EN-US")
        .writing_style(WritingStyle::Business)
        .send()
        .await?;
    for r in &improved {
        println!("{}", r.text);
    }

    Ok(())
}
