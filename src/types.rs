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

/// Which DeepL translation model to use (the `model_type` option), and — in
/// [`TextResult::model_type_used`] — which one served a response.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelType {
    /// Always use the higher-quality model, even at higher latency.
    QualityOptimized,
    /// Prefer the higher-quality model, falling back when unavailable.
    PreferQualityOptimized,
    /// Use the lower-latency model.
    LatencyOptimized,
}

/// How the translation engine splits input into sentences (`split_sentences`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum SplitSentences {
    /// No splitting; the whole input is treated as one sentence (`"0"`).
    #[serde(rename = "0")]
    Off,
    /// Split on punctuation and newlines — the default (`"1"`).
    #[serde(rename = "1")]
    All,
    /// Split on punctuation only, ignoring newlines (`"nonewlines"`).
    #[serde(rename = "nonewlines")]
    NoNewlines,
}

/// Which markup the engine should handle (the `tag_handling` option).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum TagHandling {
    /// Treat the input as XML.
    Xml,
    /// Treat the input as HTML.
    Html,
}

/// The tag-handling algorithm version (`tag_handling_version`), set on a request
/// and echoed in [`TextResult::tag_handling_version`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TagHandlingVersion {
    /// The traditional algorithm (the current default).
    V1,
    /// The improved algorithm released in October 2025.
    V2,
}

/// A single translated text result.
#[derive(Debug, Clone, Deserialize)]
pub struct TextResult {
    /// The translated text.
    pub text: String,
    /// The source language DeepL detected for the input.
    #[serde(rename = "detected_source_language")]
    pub detected_source_lang: String,
    /// Characters billed for this translation. Present only when the request
    /// set `show_billed_characters`.
    #[serde(default)]
    pub billed_characters: Option<u64>,
    /// Which model produced the translation. Present only when the request set
    /// `model_type`.
    #[serde(default)]
    pub model_type_used: Option<ModelType>,
    /// The tag-handling algorithm version used. Present only when the request
    /// set `tag_handling`.
    #[serde(default)]
    pub tag_handling_version: Option<TagHandlingVersion>,
}

/// Envelope returned by `POST /v2/translate`.
#[derive(Deserialize)]
pub(crate) struct TranslateResponse {
    pub translations: Vec<TextResult>,
}

/// A language supported by the API, as returned by `GET /v2/languages`.
///
/// `supports_formality` is only meaningful for target languages; it is absent
/// (and so deserializes to `false`) on source languages.
#[derive(Debug, Clone, Deserialize)]
pub struct Language {
    /// The language code (e.g. `"EN"`, `"DE"`, `"PT-BR"`).
    #[serde(rename = "language")]
    pub code: String,
    /// The human-readable language name (e.g. `"English"`).
    pub name: String,
    /// Whether the target language honors the `formality` option.
    #[serde(default)]
    pub supports_formality: bool,
}

/// One source/target language pair supported for glossaries, from
/// `GET /v2/glossary-language-pairs`.
#[derive(Debug, Clone, Deserialize)]
pub struct GlossaryLanguagePair {
    /// The glossary's source language code.
    pub source_lang: String,
    /// The glossary's target language code.
    pub target_lang: String,
}

#[derive(Deserialize)]
pub(crate) struct GlossaryLanguagePairs {
    pub supported_languages: Vec<GlossaryLanguagePair>,
}

/// The format of the `entries` string supplied when creating or replacing a
/// glossary dictionary (the `entries_format` field).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EntriesFormat {
    /// Tab-separated `source<TAB>target` pairs, one per line.
    Tsv,
    /// Comma-separated `source,target` pairs, one per line.
    Csv,
}

/// A glossary dictionary for one translation direction, carrying its entries.
///
/// Used both as request input (create / replace a dictionary) and as the body
/// returned by [`crate::DeepL::get_glossary_entries`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GlossaryDictionary {
    /// The source language code (e.g. `"en"`).
    pub source_lang: String,
    /// The target language code (e.g. `"de"`).
    pub target_lang: String,
    /// The entries, encoded per [`entries_format`](Self::entries_format).
    pub entries: String,
    /// How [`entries`](Self::entries) is encoded.
    pub entries_format: EntriesFormat,
}

/// Metadata for one dictionary within a glossary: the language pair and how
/// many entries it holds (no entries themselves). Returned inside [`Glossary`]
/// and by [`crate::DeepL::replace_glossary_dictionary`].
#[derive(Debug, Clone, Deserialize)]
pub struct GlossaryDictionaryInfo {
    /// The dictionary's source language code.
    pub source_lang: String,
    /// The dictionary's target language code.
    pub target_lang: String,
    /// The number of entries in the dictionary.
    pub entry_count: u64,
}

/// A multilingual (v3) glossary's metadata, as returned by the glossary
/// endpoints. The entries themselves are fetched separately via
/// [`crate::DeepL::get_glossary_entries`].
#[derive(Debug, Clone, Deserialize)]
pub struct Glossary {
    /// The server-assigned glossary ID (a UUID).
    pub glossary_id: String,
    /// The human-readable glossary name.
    pub name: String,
    /// Per-direction dictionary metadata.
    pub dictionaries: Vec<GlossaryDictionaryInfo>,
    /// The ISO-8601 creation timestamp, as returned by the API.
    pub creation_time: String,
}

#[derive(Deserialize)]
pub(crate) struct GlossaryList {
    pub glossaries: Vec<Glossary>,
}

#[derive(Deserialize)]
pub(crate) struct GlossaryEntriesResponse {
    pub dictionaries: Vec<GlossaryDictionary>,
}

/// Identifies an in-progress document translation. Both fields are needed to
/// poll status or download the result; the key is returned only once (at
/// upload), so it is retained in [`crate::Error::Document`] on failure for
/// recovery.
#[derive(Debug, Clone, Deserialize)]
pub struct DocumentHandle {
    /// The server-assigned document ID.
    pub document_id: String,
    /// The document key, required (with the ID) to poll and download.
    pub document_key: String,
}

/// The lifecycle state of a document translation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DocStatus {
    /// Accepted, not yet started.
    Queued,
    /// In progress.
    Translating,
    /// Finished; the result can be downloaded.
    Done,
    /// Failed; see [`DocumentStatus::error_message`].
    Error,
}

/// A document-status response from `POST /v2/document/{id}`.
#[derive(Debug, Clone, Deserialize)]
pub struct DocumentStatus {
    /// The current lifecycle state.
    pub status: DocStatus,
    /// Estimated seconds until completion, when translating.
    #[serde(default)]
    pub seconds_remaining: Option<u64>,
    /// Characters billed, present once done.
    #[serde(default)]
    pub billed_characters: Option<u64>,
    /// The failure reason, present when `status` is [`DocStatus::Error`].
    #[serde(default)]
    pub error_message: Option<String>,
}

/// Consumption against a single usage limit (characters or documents).
#[derive(Debug, Clone, Copy)]
pub struct UsageDetail {
    /// Amount used in the current billing period.
    pub count: u64,
    /// The limit for the current billing period.
    pub limit: u64,
}

impl UsageDetail {
    /// Whether usage has reached or exceeded the limit. DeepL does not send a
    /// flag for this; it is derived from `count`/`limit`, matching the official
    /// SDKs.
    #[must_use]
    pub fn limit_reached(&self) -> bool {
        self.count >= self.limit
    }
}

/// Account usage for the current billing period, from `GET /v2/usage`.
///
/// Which subtypes are present depends on the account: `character` is always
/// returned; `document` and `team_document` only for accounts that meter them.
#[derive(Debug, Clone)]
pub struct Usage {
    /// Character translation usage.
    pub character: Option<UsageDetail>,
    /// Per-account document usage.
    pub document: Option<UsageDetail>,
    /// Team-wide document usage.
    pub team_document: Option<UsageDetail>,
}

impl Usage {
    /// Whether any present usage subtype has reached its limit.
    #[must_use]
    pub fn any_limit_reached(&self) -> bool {
        [self.character, self.document, self.team_document]
            .into_iter()
            .flatten()
            .any(|d| d.limit_reached())
    }
}

/// Flat wire shape of `GET /v2/usage`; grouped into [`Usage`] subtypes on
/// deserialize. A subtype is present only when both its count and limit are.
#[derive(Deserialize)]
struct UsageWire {
    character_count: Option<u64>,
    character_limit: Option<u64>,
    document_count: Option<u64>,
    document_limit: Option<u64>,
    team_document_count: Option<u64>,
    team_document_limit: Option<u64>,
}

fn usage_detail(count: Option<u64>, limit: Option<u64>) -> Option<UsageDetail> {
    match (count, limit) {
        (Some(count), Some(limit)) => Some(UsageDetail { count, limit }),
        _ => None,
    }
}

impl<'de> Deserialize<'de> for Usage {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let w = UsageWire::deserialize(deserializer)?;
        Ok(Usage {
            character: usage_detail(w.character_count, w.character_limit),
            document: usage_detail(w.document_count, w.document_limit),
            team_document: usage_detail(w.team_document_count, w.team_document_limit),
        })
    }
}
