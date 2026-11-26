//! Create a multilingual glossary, read its entries back, then delete it.
//!
//! ```sh
//! DEEPL_AUTH_KEY=your-key:fx cargo run --example glossary
//! ```

use deepl::{DeepLClient, EntriesFormat, GlossaryDictionary};

#[tokio::main]
async fn main() -> Result<(), deepl::Error> {
    let key = std::env::var("DEEPL_AUTH_KEY").expect("set DEEPL_AUTH_KEY");
    let client = DeepLClient::new(key)?;

    let glossary = client
        .create_glossary(
            "Example glossary",
            vec![GlossaryDictionary {
                source_lang: "en".to_string(),
                target_lang: "de".to_string(),
                entries: "Hello\tGuten Tag".to_string(),
                entries_format: EntriesFormat::Tsv,
            }],
        )
        .await?;
    println!("created {} ({})", glossary.name, glossary.glossary_id);

    let entries = client
        .get_glossary_entries(&glossary.glossary_id, "en", "de")
        .await?;
    println!("entries:\n{}", entries.entries);

    client.delete_glossary(&glossary.glossary_id).await?;
    println!("deleted");

    Ok(())
}
