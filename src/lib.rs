//! Idiomatic, async-first Rust client for the DeepL API.
//!
//! Currently supports client construction with Free/Pro endpoint
//! auto-detection, text translation with the full option set (formality, model,
//! tag handling, glossary, style, …), the read endpoints (languages, usage,
//! glossary language pairs), document translation, and multilingual (v3)
//! glossary management. Write/rephrase is planned.
//!
//! ```no_run
//! # async fn run() -> Result<(), deepl::Error> {
//! let client = deepl::DeepL::new("your-key:fx"); // :fx => free endpoint
//! let out = client.translate_text(["Hello, world!"], "DE").send().await?;
//! println!("{}", out[0].text);
//! # Ok(())
//! # }
//! ```
#![warn(missing_docs)]

mod auth;
mod client;
mod error;
mod retry;
mod types;

pub use client::{DeepL, DeepLBuilder, DocumentUpload, TranslateText};
pub use error::Error;
pub use retry::{Sleeper, TokioSleeper};
pub use types::{
    DocStatus, DocumentHandle, DocumentStatus, EntriesFormat, Formality, Glossary,
    GlossaryDictionary, GlossaryDictionaryInfo, GlossaryLanguagePair, Language, ModelType,
    SplitSentences, TagHandling, TagHandlingVersion, TextResult, Usage, UsageDetail,
};

/// Convenience result alias used throughout the crate.
pub type Result<T> = std::result::Result<T, Error>;
