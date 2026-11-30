//! Translate a document: upload it, wait until it is translated, download the
//! result to a new file.
//!
//! ```sh
//! DEEPL_AUTH_KEY=your-key:fx cargo run --example document -- input.txt output.txt
//! ```

use std::time::Duration;

use deepl::{DeepLClient, Error};

#[tokio::main]
async fn main() -> Result<(), Error> {
    let key = std::env::var("DEEPL_AUTH_KEY").expect("set DEEPL_AUTH_KEY");
    let mut args = std::env::args().skip(1);
    let (input, output) = match (args.next(), args.next()) {
        (Some(input), Some(output)) => (input, output),
        _ => panic!("usage: document <input> <output>"),
    };
    let client = DeepLClient::new(key)?;

    match client
        .translate_document(&input, &output, "DE")
        .timeout(Duration::from_secs(600))
        .send()
        .await
    {
        Ok(status) => {
            println!("{} -> {output}", status.document_id);
            println!("billed characters: {:?}", status.billed_characters);
            Ok(())
        }
        // Once the document is uploaded, the handle allows waiting for it and
        // downloading it again without a second upload.
        Err(Error::DocumentTranslation {
            handle: Some(handle),
            source,
            ..
        }) => {
            // `source` is the cause; an error's own message does not repeat it.
            eprintln!("document {} failed: {source}", handle.document_id);
            Err(*source)
        }
        Err(e) => Err(e),
    }
}
