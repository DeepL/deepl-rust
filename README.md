# deepl-rust

Async-first Rust client library for the [DeepL API](https://developers.deepl.com).
Translate text (and, as the library matures, documents, glossaries, and more)
between any of the languages DeepL supports.

> **Status: early development.** Aims for parity with the official DeepL SDK
> family (Python/Node/Ruby/PHP/.NET). Text and document translation,
> multilingual glossaries, text improvement (write/rephrase), and style rules
> are implemented — see [Roadmap](#roadmap). Not yet published to crates.io.

## Getting an authentication key

To use this library you need a DeepL API authentication key. To get one, [create
a DeepL account][pro-account]. With a Free account you can translate up to
500,000 characters per month for free. Free API keys carry a `:fx` suffix; the
client auto-detects whether to use the Free (`api-free.deepl.com`) or Pro
(`api.deepl.com`) endpoint from the key.

## Installation

Add the crate to your `Cargo.toml` (path/git dependency until published):

```toml
[dependencies]
# Published as `deepl-rust` (the bare `deepl` name is taken on crates.io);
# imported in code as `deepl`.
deepl-rust = { git = "https://github.com/DeepLcom/deepl-rust" }
tokio = { version = "1", features = ["macros", "rt-multi-thread"] }
```

Minimum supported Rust version (MSRV): **1.75**. TLS backend is `rustls` by
default; enable the `native-tls` feature to use the platform TLS stack.

## Usage

### Translating text

```rust
#[tokio::main]
async fn main() -> Result<(), deepl::Error> {
    let client = deepl::DeepL::new("your-key:fx"); // :fx => Free endpoint

    let results = client.translate_text(["Hello, world!"], "DE").send().await?;
    println!("{}", results[0].text);              // "Hallo, Welt!"
    println!("{}", results[0].detected_source_lang); // "EN"

    Ok(())
}
```

Point the client at a mock or on-prem server with the builder (`build()` returns
`Result`, since options like a proxy URL can be invalid):

```rust
let client = deepl::DeepL::builder("your-key").server_url("http://localhost:3000").build()?;
```

### Languages and usage

```rust
let targets = client.get_target_languages().await?;
for lang in &targets {
    println!("{} ({}) formality={}", lang.code, lang.name, lang.supports_formality);
}

let usage = client.get_usage().await?;
if usage.any_limit_reached() {
    eprintln!("a usage limit has been reached this billing period");
}
```

### Improving text (write/rephrase)

```rust
use deepl::WritingStyle;

let improved = client
    .rephrase_text(["How are you?"])
    .target_lang("EN-US")
    .writing_style(WritingStyle::Business) // or .tone(Tone::Confident)
    .send()
    .await?;
println!("{}", improved[0].text);
```

### Glossaries

Glossaries are multilingual (v3): one glossary holds a dictionary per language
direction, each supplied as TSV or CSV.

```rust
use deepl::{EntriesFormat, GlossaryDictionary};

let glossary = client
    .create_glossary(
        "My Glossary",
        vec![GlossaryDictionary {
            source_lang: "en".into(),
            target_lang: "de".into(),
            entries: "Hello\tGuten Tag".into(),
            entries_format: EntriesFormat::Tsv,
        }],
    )
    .await?;

let entries = client.get_glossary_entries(&glossary.glossary_id, "en", "de").await?;
println!("{}", entries.entries);

client.delete_glossary(&glossary.glossary_id).await?;
```

### Exceptions

All fallible operations return `Result<T, deepl::Error>`. The error enum maps
DeepL's status codes to typed variants:

| Variant | Meaning |
|---|---|
| `Error::Auth` | 403 — auth key rejected |
| `Error::TooManyRequests` | 429 — rate limited |
| `Error::Quota` | 456 — character quota exhausted |
| `Error::Api { status, body }` | any other non-success status |
| `Error::Network(_)` | transport-level failure |
| `Error::Document { handle, message }` | document translation failed; handle retained for recovery |
| `Error::Io(_)` | local file read/write failure (document APIs) |
| `Error::Config(_)` | invalid client configuration (e.g. a malformed proxy URL) |

### Configuration

`DeepL::new` is the zero-config constructor; `DeepL::builder` exposes the knobs
(and returns `Result`, since e.g. a proxy URL can be invalid):

```rust
use std::time::Duration;

let client = deepl::DeepL::builder("your-key:fx")
    .timeout(Duration::from_secs(30))
    .proxy("http://proxy.internal:8080")
    .user_agent("my-app/1.0")
    .build()?;
```

- **Endpoint** — auto-detected from the `:fx` suffix; override with `server_url(...)`.
- **User-Agent** — defaults to `deepl-rust/<version> (<os>; <arch>)`;
  `send_platform_info(false)` drops the `(os; arch)` suffix, or `user_agent(..)`
  overrides it entirely.
- **Timeout / proxy** — `timeout(..)`, `proxy(..)`.
- **TLS** — `rustls` by default; `danger_accept_invalid_certs(true)` disables
  verification (testing only).
- **Retries** — automatic on 429/5xx with full-jitter backoff (see above).
- **Connection pooling** — on by default; the client is cheap to clone.

## Roadmap

The target scope matches the official SDKs.

| Capability | Status |
|---|---|
| Translate text (basic) | ✅ implemented |
| Translate text — full options (formality, glossary, context, model, tags) | ✅ implemented |
| List languages / usage | ✅ implemented |
| Document translation | ✅ implemented |
| Glossaries (v3 multilingual) | ✅ implemented |
| Write / rephrase, style rules, TM list | ✅ implemented |
| Realtime voice, admin, glossary v2 | ⛔ out of scope |

## Issues

If you experience problems, or would like to request a new feature, please open
an issue.

## Development

```bash
cargo build
cargo test            # unit + wiremock integration; live test runs when DEEPL_API_KEY is set
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
```

This project follows TDD, [Conventional Commits][conv], and [Keep a
Changelog][kac]. See [CONTRIBUTING.md](CONTRIBUTING.md) and
[CLAUDE.md](CLAUDE.md).

## License

[MIT](LICENSE).

[pro-account]: https://www.deepl.com/pro?utm_source=github&utm_medium=github-rust-readme
[conv]: https://www.conventionalcommits.org/
[kac]: https://keepachangelog.com/
