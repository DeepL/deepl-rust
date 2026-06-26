use serde::{Deserialize, Serialize};

/// Target-language formality preference.
///
/// Only honored by target languages that support formality.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Formality {
    /// Default formality for the target language.
    Default,
    /// More formal language.
    More,
    /// More informal language.
    Less,
    /// Prefer more formal language, but don't fail if unsupported.
    PreferMore,
    /// Prefer more informal language, but don't fail if unsupported.
    PreferLess,
}

/// A single translated text result.
#[derive(Debug, Clone, Deserialize)]
pub struct TextResult {
    /// The translated text.
    pub text: String,
    /// The source language DeepL detected for the input.
    #[serde(rename = "detected_source_language")]
    pub detected_source_lang: String,
}

/// Envelope returned by `POST /v2/translate`.
#[derive(Deserialize)]
pub(crate) struct TranslateResponse {
    pub translations: Vec<TextResult>,
}
