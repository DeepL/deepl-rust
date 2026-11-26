//! Create a multilingual glossary, read its entries back, then delete it.
//!
//! ```sh
//! DEEPL_AUTH_KEY=your-key:fx cargo run --example glossary
//! ```

use deepl::{DeepLClient, MultilingualGlossaryDictionaryEntries};

#[tokio::main]
async fn main() -> Result<(), deepl::Error> {
    let key = std::env::var("DEEPL_AUTH_KEY").expect("set DEEPL_AUTH_KEY");
    let client = DeepLClient::new(key)?;

    let glossary = client
        .create_multilingual_glossary(
            "Example glossary",
            [MultilingualGlossaryDictionaryEntries::new(
                "en",
                "de",
                [("Hello", "Guten Tag")],
            )],
        )
        .send()
        .await?;
    println!("created {} ({})", glossary.name, glossary.glossary_id);

    let dictionary = client
        .get_multilingual_glossary_dictionary_entries(&glossary, "en", "de")
        .await?;
    for (source, target) in dictionary.entries.iter() {
        println!("{source} -> {target}");
    }

    client.delete_multilingual_glossary(&glossary).await?;
    println!("deleted");

    Ok(())
}
