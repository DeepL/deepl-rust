//! Improve a piece of text with the write API: rephrase, then correct.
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
        .rephrase_text("how are you")
        .target_lang("EN-US")
        .writing_style(WritingStyle::Business)
        .send()
        .await?;
    println!("{}", improved.text);

    let corrected = client.correct_text("How are yuo?").send().await?;
    println!("{}", corrected.text);

    Ok(())
}
