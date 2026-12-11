use std::collections::{BTreeMap, HashMap};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::error::Error;

/// A value of an open enum that this version of the crate does not know.
///
/// It cannot be built or matched by its text: a later version can add a
/// variant for the value, and code that matched the text would then silently
/// stop matching. Build one through the enum's `From<&str>`, read it with
/// [`as_str`](Self::as_str), and compare enum values with their `as_str()`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct UnknownValue(String);

impl UnknownValue {
    /// The value as sent on the wire.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for UnknownValue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Defines an open enum: known wire values map to variants, any other string
/// lands in `Unknown`, so a value the API adds later never fails a call.
macro_rules! open_enum {
    (
        $(#[$meta:meta])*
        pub enum $name:ident {
            $( $(#[$vmeta:meta])* $variant:ident => $wire:literal $(| $alias:literal)*, )+
        }
    ) => {
        $(#[$meta])*
        #[derive(Debug, Clone, PartialEq, Eq, Hash)]
        #[non_exhaustive]
        pub enum $name {
            $( $(#[$vmeta])* $variant, )+
            /// A value this version of the crate does not know, sent and
            /// received as given. Build it with `From<&str>`.
            Unknown(UnknownValue),
        }

        impl $name {
            /// The value as sent on the wire.
            #[must_use]
            pub fn as_str(&self) -> &str {
                match self {
                    $( Self::$variant => $wire, )+
                    Self::Unknown(value) => value.as_str(),
                }
            }
        }

        impl From<&str> for $name {
            fn from(value: &str) -> Self {
                match value {
                    $( $wire $(| $alias)* => Self::$variant, )+
                    other => Self::Unknown(UnknownValue(other.to_string())),
                }
            }
        }

        impl From<String> for $name {
            fn from(value: String) -> Self {
                match value.as_str() {
                    $( $wire $(| $alias)* => Self::$variant, )+
                    _ => Self::Unknown(UnknownValue(value)),
                }
            }
        }

        impl From<&$name> for $name {
            fn from(value: &$name) -> Self {
                value.clone()
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(self.as_str())
            }
        }

        impl Serialize for $name {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.serialize_str(self.as_str())
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                String::deserialize(deserializer).map(Self::from)
            }
        }
    };
}

open_enum! {
    /// Target-language formality preference (the `formality` option).
    ///
    /// Only honored by target languages that support formality.
    pub enum Formality {
        /// Default formality for the target language.
        Default => "default",
        /// More formal language.
        More => "more",
        /// More informal language.
        Less => "less",
        /// Prefer more formal language, but don't fail if unsupported.
        PreferMore => "prefer_more",
        /// Prefer more informal language, but don't fail if unsupported.
        PreferLess => "prefer_less",
    }
}

open_enum! {
    /// Which DeepL translation model to use (the `model_type` option), and — in
    /// [`TextResult::model_type_used`] — which one served a response.
    pub enum ModelType {
        /// Always use the higher-quality model, even at higher latency.
        QualityOptimized => "quality_optimized",
        /// Prefer the higher-quality model, falling back when unavailable.
        PreferQualityOptimized => "prefer_quality_optimized",
        /// Use the lower-latency model.
        LatencyOptimized => "latency_optimized",
    }
}

open_enum! {
    /// How the translation engine splits input into sentences (the
    /// `split_sentences` option).
    pub enum SentenceSplittingMode {
        /// Split on punctuation and newlines — the default (`"1"`).
        All => "1",
        /// No splitting; the whole input is treated as one sentence (`"0"`).
        Off => "0",
        /// Split on punctuation only, ignoring newlines (`"nonewlines"`).
        NoNewlines => "nonewlines",
    }
}

open_enum! {
    /// Which markup the engine should handle (the `tag_handling` option).
    pub enum TagHandlingMode {
        /// Treat the input as HTML.
        Html => "html",
        /// Treat the input as XML.
        Xml => "xml",
    }
}

open_enum! {
    /// The tag-handling algorithm version (the `tag_handling_version` option),
    /// set on a request and echoed in [`TextResult::tag_handling_version`].
    pub enum TagHandlingVersion {
        /// The traditional algorithm (the current default).
        V1 => "v1",
        /// The improved algorithm released in October 2025.
        V2 => "v2",
    }
}

/// A single translated text result.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct TextResult {
    /// The translated text.
    pub text: String,
    /// The source language DeepL detected for the input.
    #[serde(rename = "detected_source_language")]
    pub detected_source_lang: String,
    /// Characters billed for this translation. `translate_text` always
    /// requests it; if a request turns it off through `extra_body_parameters`,
    /// it reads as `0`.
    #[serde(default)]
    pub billed_characters: u64,
    /// Which model produced the translation. Present only when the request set
    /// `model_type`.
    #[serde(default)]
    pub model_type_used: Option<ModelType>,
    /// The tag-handling algorithm version used. Present only when the request
    /// set `tag_handling`.
    #[serde(default)]
    pub tag_handling_version: Option<TagHandlingVersion>,
    /// How the request's customizations applied to this text. Present only
    /// when the request triggers it: `show_translation_memory_matches(true)`,
    /// several translation memories of which one was left out or not searched
    /// in full, or `on_no_match` with a glossary.
    #[serde(default)]
    pub customizations: Option<TextResultCustomizations>,
}

/// The per-text `customizations` object of a translation result
/// ([`TextResult::customizations`]).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct TextResultCustomizations {
    /// The glossaries applied to this text; empty when every glossary was
    /// skipped. Returned when the request sets `on_no_match` with a glossary.
    #[serde(default)]
    pub glossary_ids: Option<Vec<String>>,
    /// The translation memories left out for this text, when the request
    /// lists several.
    #[serde(default)]
    pub skipped_translation_memories: Option<Vec<SkippedTranslationMemory>>,
    /// Whether the translation memories were too large to search in full.
    #[serde(default)]
    pub translation_memory_search_capped: Option<bool>,
    /// The translation memory segments integrated into the translated text,
    /// in text order. Returned when the request sets
    /// `show_translation_memory_matches(true)`; `Some` of an empty list means
    /// nothing from the translation memory reached the output.
    #[serde(default)]
    pub translation_memory_matches: Option<Vec<TranslationMemoryMatch>>,
}

/// A translation memory segment integrated into the translated text
/// ([`TextResultCustomizations::translation_memory_matches`]). A fuzzy match
/// that was adapted can be reported in several pieces.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct TranslationMemoryMatch {
    /// The ID of the translation memory the segment came from.
    #[serde(default)]
    pub translation_memory_id: Option<String>,
    /// The ID of the matched segment inside the translation memory.
    #[serde(default)]
    pub segment_id: Option<String>,
    /// Similarity between the source text and the matched segment, up to
    /// 100 (identical).
    #[serde(default)]
    pub match_score: Option<f64>,
    /// Where the segment appears in [`TextResult::text`]. `None` when the
    /// request sets `tag_handling`.
    #[serde(default)]
    pub text_ranges: Option<Vec<TextRange>>,
}

/// A half-open range `[start, end)` of the translated text
/// ([`TranslationMemoryMatch::text_ranges`]).
///
/// The offsets count Unicode code points, not bytes, so they do not index the
/// `String` directly; they are passed through as the API returns them. Index
/// them with `text.chars()`, e.g.
/// `text.chars().skip(start as usize).take((end - start) as usize)`. A range
/// that does not start the text includes the whitespace before the segment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct TextRange {
    /// Code point index of the first code point of the range.
    pub start: u64,
    /// Code point index one past the last code point of the range.
    pub end: u64,
}

/// A translation memory left out of a translation
/// ([`TextResultCustomizations::skipped_translation_memories`]).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct SkippedTranslationMemory {
    /// The ID of the skipped translation memory.
    #[serde(default)]
    pub translation_memory_id: Option<String>,
    /// Why it was skipped, e.g. `not_found` or `language_pair_not_supported`.
    #[serde(default)]
    pub reason: Option<String>,
}

open_enum! {
    /// What happens to a text when a glossary in
    /// [`TranslationCustomizations::glossary_ids`] has no dictionary for its
    /// language pair (the `on_no_match` customization). Applies to glossaries
    /// only.
    pub enum OnNoMatch {
        /// Reject the request (the API default).
        Fail => "fail",
        /// Translate the text without that glossary.
        Skip => "skip",
    }
}

/// The customizations of a text translation (the `customizations` option of
/// [`TranslateText`](crate::TranslateText)). Only the fields you set are
/// sent; field limits are checked by the API.
#[derive(Debug, Clone, PartialEq, Default)]
#[non_exhaustive]
pub struct TranslationCustomizations {
    glossary_ids: Option<Vec<String>>,
    style_rule_id: Option<String>,
    custom_instructions: Option<Vec<String>>,
    translation_memories: Option<Vec<TranslationMemoryCustomization>>,
    example_document_ids: Option<Vec<String>>,
    on_no_match: Option<OnNoMatch>,
}

/// Wire form of [`TranslationCustomizations`], kept out of the public API.
#[derive(Serialize)]
pub(crate) struct TranslationCustomizationsWire<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    glossary_ids: Option<&'a [String]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    style_rule_id: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    custom_instructions: Option<&'a [String]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    translation_memories: Option<Vec<TranslationMemoryWire<'a>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    example_document_ids: Option<&'a [String]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    on_no_match: Option<&'a OnNoMatch>,
}

#[derive(Serialize)]
pub(crate) struct TranslationMemoryWire<'a> {
    id: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    threshold: Option<u8>,
}

impl TranslationCustomizations {
    pub(crate) fn wire(&self) -> TranslationCustomizationsWire<'_> {
        TranslationCustomizationsWire {
            glossary_ids: self.glossary_ids.as_deref(),
            style_rule_id: self.style_rule_id.as_deref(),
            custom_instructions: self.custom_instructions.as_deref(),
            translation_memories: self.translation_memories.as_ref().map(|memories| {
                memories
                    .iter()
                    .map(|m| TranslationMemoryWire {
                        id: &m.id,
                        threshold: m.threshold,
                    })
                    .collect()
            }),
            example_document_ids: self.example_document_ids.as_deref(),
            on_no_match: self.on_no_match.as_ref(),
        }
    }
}

impl TranslationCustomizations {
    /// Customizations with nothing set; sent as `{}`.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Use up to five glossaries, by ID or as [`MultilingualGlossaryInfo`]
    /// values.
    #[must_use]
    pub fn glossary_ids<G: Into<MultilingualGlossaryRef>>(
        mut self,
        glossaries: impl IntoIterator<Item = G>,
    ) -> Self {
        self.glossary_ids = Some(glossaries.into_iter().map(|g| g.into().0).collect());
        self
    }

    /// Apply a style rule list, by ID or as a [`StyleRuleInfo`].
    #[must_use]
    pub fn style_rule(mut self, style_rule: impl Into<StyleRuleRef>) -> Self {
        self.style_rule_id = Some(style_rule.into().0);
        self
    }

    /// Up to ten natural-language instructions that customize the
    /// translation.
    #[must_use]
    pub fn custom_instructions<S: Into<String>>(
        mut self,
        instructions: impl IntoIterator<Item = S>,
    ) -> Self {
        self.custom_instructions = Some(instructions.into_iter().map(Into::into).collect());
        self
    }

    /// Use up to five translation memories; the API applies the best match
    /// across all of them. One threshold applies to all: set it on the first
    /// entry or give every entry the same value.
    #[must_use]
    pub fn translation_memories(
        mut self,
        translation_memories: impl IntoIterator<Item = TranslationMemoryCustomization>,
    ) -> Self {
        self.translation_memories = Some(translation_memories.into_iter().collect());
        self
    }

    /// Use example documents, by ID.
    #[must_use]
    pub fn example_document_ids<E: Into<ExampleDocumentRef>>(
        mut self,
        example_documents: impl IntoIterator<Item = E>,
    ) -> Self {
        self.example_document_ids =
            Some(example_documents.into_iter().map(|e| e.into().0).collect());
        self
    }

    /// What happens when a glossary has no dictionary for the language pair.
    #[must_use]
    pub fn on_no_match(mut self, on_no_match: impl Into<OnNoMatch>) -> Self {
        self.on_no_match = Some(on_no_match.into());
        self
    }
}

/// A translation memory entry of
/// [`TranslationCustomizations::translation_memories`].
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct TranslationMemoryCustomization {
    id: String,
    threshold: Option<u8>,
}

impl TranslationMemoryCustomization {
    /// Use a translation memory, by ID or as a [`TranslationMemoryInfo`].
    #[must_use]
    pub fn new(translation_memory: impl Into<TranslationMemoryRef>) -> Self {
        Self {
            id: translation_memory.into().0,
            threshold: None,
        }
    }

    /// Minimum match percentage for a translation-memory segment to apply.
    #[must_use]
    pub fn threshold(mut self, threshold: u8) -> Self {
        self.threshold = Some(threshold);
        self
    }
}

/// Envelope returned by `POST /v2/translate`.
#[derive(Deserialize)]
pub(crate) struct TranslateResponse {
    pub translations: Vec<TextResult>,
}

/// A language for text translation, from
/// [`get_source_languages`](crate::DeepLClient::get_source_languages) or
/// [`get_target_languages`](crate::DeepLClient::get_target_languages).
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Language {
    /// The language code in upper case (e.g. `"EN"`, `"DE"`, `"PT-BR"`).
    pub code: String,
    /// The language name in English (e.g. `"English"`).
    pub name: String,
    /// Whether the target language supports the `formality` option. `None` on
    /// source languages.
    pub supports_formality: Option<bool>,
}

impl Language {
    /// A language with the given code and name; `supports_formality` is `None`.
    pub fn new(code: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            name: name.into(),
            supports_formality: None,
        }
    }
}

/// One source/target language pair supported for glossaries, from
/// [`get_glossary_languages`](crate::DeepLClient::get_glossary_languages).
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct GlossaryLanguagePair {
    /// The glossary's source language code, in upper case.
    pub source_lang: String,
    /// The glossary's target language code, in upper case.
    pub target_lang: String,
}

impl GlossaryLanguagePair {
    /// A pair of the given source and target language codes.
    pub fn new(source_lang: impl Into<String>, target_lang: impl Into<String>) -> Self {
        Self {
            source_lang: source_lang.into(),
            target_lang: target_lang.into(),
        }
    }
}

open_enum! {
    /// A DeepL API resource that languages can be queried for (the `resource`
    /// argument of
    /// [`get_languages_for_resource`](crate::DeepLClient::get_languages_for_resource)),
    /// and in [`LanguageResource::name`].
    pub enum LanguageResourceName {
        /// Text translation.
        TranslateText => "translate_text",
        /// Document translation.
        TranslateDocument => "translate_document",
        /// Glossaries.
        Glossary => "glossary",
        /// Voice.
        Voice => "voice",
        /// Write (rephrase and correct).
        Write => "write",
        /// Style rules.
        StyleRules => "style_rules",
        /// Translation memories.
        TranslationMemory => "translation_memory",
    }
}

open_enum! {
    /// Languages and features to include in addition to stable ones (the
    /// `include` option of
    /// [`get_languages_for_resource`](crate::DeepLClient::get_languages_for_resource)).
    pub enum LanguageInclude {
        /// Languages and features in beta.
        Beta => "beta",
        /// Features that rely on third-party service providers.
        External => "external",
    }
}

/// A feature of a [`LanguageResource`], and which side of a language pair
/// must support it.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct ResourceFeature {
    /// The feature name, matching the keys of [`LanguageSupport::features`].
    pub name: String,
    /// Whether the source language must support the feature. `false` when the
    /// API omits it.
    #[serde(default)]
    pub needs_source_support: bool,
    /// Whether the target language must support the feature. `false` when the
    /// API omits it.
    #[serde(default)]
    pub needs_target_support: bool,
}

/// A DeepL API resource and its features, from
/// [`get_language_resources`](crate::DeepLClient::get_language_resources).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct LanguageResource {
    /// The resource name.
    pub name: LanguageResourceName,
    /// The resource's features, keyed by feature name.
    #[serde(deserialize_with = "features_by_name")]
    pub features: HashMap<String, ResourceFeature>,
}

fn features_by_name<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<HashMap<String, ResourceFeature>, D::Error> {
    let list = Vec::<ResourceFeature>::deserialize(deserializer)?;
    Ok(list.into_iter().map(|f| (f.name.clone(), f)).collect())
}

/// Support of one feature by a [`LanguageSupport`] language.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct LanguageFeature {
    /// The feature's availability for this language (e.g. `"stable"`,
    /// `"beta"`).
    pub status: String,
}

/// A language supported by a resource, from
/// [`get_languages_for_resource`](crate::DeepLClient::get_languages_for_resource).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct LanguageSupport {
    /// The language code as the API returns it (BCP 47, e.g. `"de"`,
    /// `"en-US"`).
    #[serde(rename = "lang")]
    pub code: String,
    /// The language name in English.
    pub name: String,
    /// The language's availability (e.g. `"stable"`, `"beta"`).
    pub status: String,
    /// Whether the language can be the source language of the resource.
    pub usable_as_source: bool,
    /// Whether the language can be the target language of the resource.
    pub usable_as_target: bool,
    /// The features the language supports with the resource, keyed by feature
    /// name.
    pub features: HashMap<String, LanguageFeature>,
}

/// Source/target term pairs of one glossary dictionary, in insertion order.
///
/// Build it from pairs (`GlossaryEntries::from([("Hello", "Hallo")])`, or
/// `collect()` an iterator of pairs) or parse it from TSV with
/// [`from_tsv`](Self::from_tsv). Adding a source term that is already present
/// replaces its target.
///
/// Terms are checked when a request sends them: each term is trimmed, and what
/// is left must not be empty or contain a control character (C0, C1, U+2028 or
/// U+2029); otherwise the call returns [`Error::Argument`] without sending a
/// request.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GlossaryEntries {
    entries: Vec<(String, String)>,
}

impl GlossaryEntries {
    /// No entries.
    pub fn new() -> Self {
        Self::default()
    }

    /// Parse TSV: one `source<TAB>target` pair per line; empty lines are
    /// skipped.
    ///
    /// Returns [`Error::Argument`] for a line without exactly one tab, or a
    /// source term that appears twice.
    pub fn from_tsv(tsv: &str) -> Result<Self, Error> {
        let mut entries = Self::new();
        for line in tsv.split("\r\n").flat_map(|l| l.split(['\n', '\r'])) {
            if line.is_empty() {
                continue;
            }
            let mut parts = line.split('\t');
            let (Some(source), Some(target), None) = (parts.next(), parts.next(), parts.next())
            else {
                return Err(Error::argument(format!(
                    "glossary entry must contain exactly one tab: {line:?}"
                )));
            };
            if entries.get(source).is_some() {
                return Err(Error::argument(format!(
                    "duplicate source term in glossary entries: {source:?}"
                )));
            }
            entries.insert(source, target);
        }
        Ok(entries)
    }

    /// Write the entries as TSV, one `source<TAB>target` pair per line, each
    /// term trimmed.
    ///
    /// Returns [`Error::Argument`] if a term is empty after trimming or
    /// contains a control character.
    pub fn to_tsv(&self) -> Result<String, Error> {
        let mut lines = Vec::with_capacity(self.entries.len());
        for (source, target) in &self.entries {
            let (source, target) = (
                check_term(source, "glossary term")?,
                check_term(target, "glossary term")?,
            );
            lines.push(format!("{source}\t{target}"));
        }
        Ok(lines.join("\n"))
    }

    /// Add a pair; an existing source term gets the new target, which is
    /// returned in place of the old one.
    pub fn insert(
        &mut self,
        source: impl Into<String>,
        target: impl Into<String>,
    ) -> Option<String> {
        let (source, target) = (source.into(), target.into());
        match self.entries.iter_mut().find(|(s, _)| *s == source) {
            Some((_, old)) => Some(std::mem::replace(old, target)),
            None => {
                self.entries.push((source, target));
                None
            }
        }
    }

    /// The target term for `source`, if present.
    pub fn get(&self, source: &str) -> Option<&str> {
        self.entries
            .iter()
            .find(|(s, _)| s == source)
            .map(|(_, t)| t.as_str())
    }

    /// The pairs, in insertion order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.entries.iter().map(|(s, t)| (s.as_str(), t.as_str()))
    }

    /// The number of pairs.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether there are no pairs.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

impl<K: Into<String>, V: Into<String>> FromIterator<(K, V)> for GlossaryEntries {
    fn from_iter<I: IntoIterator<Item = (K, V)>>(iter: I) -> Self {
        let mut entries = Self::new();
        for (source, target) in iter {
            entries.insert(source, target);
        }
        entries
    }
}

impl<K: Into<String>, V: Into<String>, const N: usize> From<[(K, V); N]> for GlossaryEntries {
    fn from(pairs: [(K, V); N]) -> Self {
        pairs.into_iter().collect()
    }
}

/// Trim a glossary or spoken term and check what is left; `kind` names it in
/// the error.
pub(crate) fn check_term<'a>(term: &'a str, kind: &str) -> Result<&'a str, Error> {
    let trimmed = term.trim();
    if trimmed.is_empty() {
        return Err(Error::argument(format!(
            "{kind} must not be empty: {term:?}"
        )));
    }
    let invalid =
        |c: char| matches!(c, '\u{0}'..='\u{1f}' | '\u{80}'..='\u{9f}' | '\u{2028}' | '\u{2029}');
    if trimmed.contains(invalid) {
        return Err(Error::argument(format!(
            "{kind} contains a control character: {trimmed:?}"
        )));
    }
    Ok(trimmed)
}

/// One glossary dictionary with its entries: the input of the glossary create,
/// update and replace calls, and what
/// [`get_multilingual_glossary_dictionary_entries`](crate::DeepLClient::get_multilingual_glossary_dictionary_entries)
/// returns.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct MultilingualGlossaryDictionaryEntries {
    /// The source language code (e.g. `"en"`).
    pub source_lang: String,
    /// The target language code (e.g. `"de"`).
    pub target_lang: String,
    /// The entries.
    pub entries: GlossaryEntries,
}

impl MultilingualGlossaryDictionaryEntries {
    /// A dictionary for `source_lang` to `target_lang`.
    pub fn new(
        source_lang: impl Into<String>,
        target_lang: impl Into<String>,
        entries: impl Into<GlossaryEntries>,
    ) -> Self {
        Self {
            source_lang: source_lang.into(),
            target_lang: target_lang.into(),
            entries: entries.into(),
        }
    }
}

/// One dictionary of a glossary without its entries: the language pair and how
/// many entries it holds. Part of [`MultilingualGlossaryInfo`]; also returned by
/// [`replace_multilingual_glossary_dictionary`](crate::DeepLClient::replace_multilingual_glossary_dictionary).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct MultilingualGlossaryDictionaryInfo {
    /// The dictionary's source language code.
    pub source_lang: String,
    /// The dictionary's target language code.
    pub target_lang: String,
    /// The number of entries in the dictionary.
    pub entry_count: u32,
}

/// A multilingual glossary's metadata, without entries; fetch those with
/// [`get_multilingual_glossary_dictionary_entries`](crate::DeepLClient::get_multilingual_glossary_dictionary_entries).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct MultilingualGlossaryInfo {
    /// The glossary ID.
    pub glossary_id: String,
    /// The glossary name.
    pub name: String,
    /// The glossary's dictionaries, one per language pair.
    pub dictionaries: Vec<MultilingualGlossaryDictionaryInfo>,
    /// When the glossary was created.
    pub creation_time: DateTime<Utc>,
}

#[derive(Deserialize)]
pub(crate) struct MultilingualGlossaryList {
    pub glossaries: Vec<MultilingualGlossaryInfo>,
}

#[derive(Deserialize)]
pub(crate) struct DictionaryEntriesList {
    pub dictionaries: Vec<DictionaryEntriesWire>,
}

#[derive(Deserialize)]
pub(crate) struct DictionaryEntriesWire {
    pub source_lang: String,
    pub target_lang: String,
    pub entries: String,
}

open_enum! {
    /// The desired register of a rephrased text (the `writing_style` option of
    /// `rephrase_text`). The API rejects a request that also sets a
    /// [`WritingTone`].
    pub enum WritingStyle {
        /// The default style for the target language.
        Default => "default",
        /// Plain, easy-to-read language.
        Simple => "simple",
        /// Professional, business-appropriate language.
        Business => "business",
        /// Formal, academic language.
        Academic => "academic",
        /// Relaxed, informal language.
        Casual => "casual",
        /// Prefer the simple style, but don't fail if unsupported.
        PreferSimple => "prefer_simple",
        /// Prefer the business style, but don't fail if unsupported.
        PreferBusiness => "prefer_business",
        /// Prefer the academic style, but don't fail if unsupported.
        PreferAcademic => "prefer_academic",
        /// Prefer the casual style, but don't fail if unsupported.
        PreferCasual => "prefer_casual",
    }
}

open_enum! {
    /// The desired tone of a rephrased text (the `tone` option of
    /// `rephrase_text`). The API rejects a request that also sets a
    /// [`WritingStyle`].
    pub enum WritingTone {
        /// The default tone for the target language.
        Default => "default",
        /// Eager and energetic.
        Enthusiastic => "enthusiastic",
        /// Warm and approachable.
        Friendly => "friendly",
        /// Assertive and self-assured.
        Confident => "confident",
        /// Tactful and measured.
        Diplomatic => "diplomatic",
        /// Prefer the enthusiastic tone, but don't fail if unsupported.
        PreferEnthusiastic => "prefer_enthusiastic",
        /// Prefer the friendly tone, but don't fail if unsupported.
        PreferFriendly => "prefer_friendly",
        /// Prefer the confident tone, but don't fail if unsupported.
        PreferConfident => "prefer_confident",
        /// Prefer the diplomatic tone, but don't fail if unsupported.
        PreferDiplomatic => "prefer_diplomatic",
    }
}

/// One improved text from `rephrase_text` or `correct_text`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct WriteResult {
    /// The improved text.
    pub text: String,
    /// The source language DeepL detected for the input.
    pub detected_source_language: String,
    /// The language of the improved text.
    pub target_language: String,
}

/// Envelope returned by `POST /v2/write/rephrase` and `POST /v2/write/correct`.
#[derive(Deserialize)]
pub(crate) struct WriteResponse {
    pub improvements: Vec<WriteResult>,
}

/// The configured rules of a style rule list: category → rule → option, in
/// the wire shape (e.g. `dates_and_times` → `calendar_era` → `use_bc_and_ad`).
/// Open: categories, rules and options are sent and returned as given.
pub type ConfiguredRules = BTreeMap<String, BTreeMap<String, String>>;

/// A custom instruction of a style rule list: a free-text directive, optionally
/// scoped to one source language, that supplements the configured rules.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct CustomInstruction {
    /// The server-assigned instruction ID.
    pub id: String,
    /// A short human-readable label.
    pub label: String,
    /// The instruction text applied during translation.
    pub prompt: String,
    /// The source language the instruction applies to; `None` for every
    /// source language.
    #[serde(default)]
    pub source_language: Option<String>,
}

/// A style rule list (`/v3/style_rules`): named, per-language formatting and
/// spelling conventions plus optional [`CustomInstruction`]s.
///
/// `configured_rules` and `custom_instructions` are present on detailed
/// responses and `None` in a list fetched without `detailed(true)`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct StyleRuleInfo {
    /// The style rule list ID (the `style_id` sent by `translate_text`).
    pub style_id: String,
    /// The human-readable name.
    pub name: String,
    /// When the list was created.
    pub creation_time: DateTime<Utc>,
    /// When the list was last changed.
    pub updated_time: DateTime<Utc>,
    /// The language the rules apply to.
    pub language: String,
    /// The revision, increased by every change.
    pub version: u32,
    /// The configured rules (detailed responses only).
    #[serde(default)]
    pub configured_rules: Option<ConfiguredRules>,
    /// The custom instructions (detailed responses only).
    #[serde(default)]
    pub custom_instructions: Option<Vec<CustomInstruction>>,
}

#[derive(Deserialize)]
pub(crate) struct StyleRuleList {
    pub style_rules: Vec<StyleRuleInfo>,
}

/// A style profile: a named set of linked glossaries, style rule lists and
/// translation memories that `translate_text` applies through
/// [`TranslateText::style_profile`](crate::TranslateText::style_profile).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct StyleProfile {
    /// The style profile ID (the `style_profile_id` sent by `translate_text`).
    pub style_profile_id: String,
    /// The human-readable name.
    pub name: String,
    /// The free-text description, if the profile has one.
    pub description: Option<String>,
    /// The industry the profile is written for, if it has one.
    pub industry: Option<String>,
    /// The IDs of the linked glossaries, highest priority first.
    pub glossary_ids: Vec<String>,
    /// The IDs of the linked style rule lists.
    pub style_rule_ids: Vec<String>,
    /// The IDs of the linked translation memories.
    pub translation_memory_ids: Vec<String>,
    /// Whether the order of `glossary_ids` sets the glossaries' priority.
    pub glossary_priority_order_enabled: bool,
    /// When the profile was created.
    pub creation_time: DateTime<Utc>,
    /// When the profile was last changed.
    pub updated_time: DateTime<Utc>,
}

#[derive(Deserialize)]
pub(crate) struct StyleProfileList {
    pub style_profiles: Vec<StyleProfile>,
}

/// The terms of one language in a spoken terms collection: the input of
/// [`create_spoken_terms`](crate::DeepLClient::create_spoken_terms),
/// [`update_spoken_terms`](crate::DeepLClient::update_spoken_terms) and
/// [`replace_spoken_terms_list`](crate::DeepLClient::replace_spoken_terms_list),
/// and what [`get_spoken_terms_entries`](crate::DeepLClient::get_spoken_terms_entries)
/// returns.
///
/// Terms are checked when a request sends them: each term is trimmed, and what
/// is left must not be empty or contain a control character (C0, C1, U+2028 or
/// U+2029); otherwise the call returns [`Error::Argument`] without sending a
/// request. The trimmed terms are sent, one per line.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct SpokenTermsEntries {
    /// The language code of the terms (e.g. `"en"`).
    pub lang: String,
    /// The terms.
    pub entries: Vec<String>,
}

impl SpokenTermsEntries {
    /// The terms `entries` for `lang`.
    pub fn new<S: Into<String>>(
        lang: impl Into<String>,
        entries: impl IntoIterator<Item = S>,
    ) -> Self {
        Self {
            lang: lang.into(),
            entries: entries.into_iter().map(Into::into).collect(),
        }
    }
}

/// One term list of a spoken terms collection without its terms: the language
/// and how many terms it holds. Part of [`SpokenTerms`]; also returned by
/// [`replace_spoken_terms_list`](crate::DeepLClient::replace_spoken_terms_list).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct SpokenTermsList {
    /// The language code of the list.
    pub lang: String,
    /// The number of terms in the list.
    pub entry_count: u32,
}

/// A spoken terms collection's metadata, without the terms; fetch those with
/// [`get_spoken_terms_entries`](crate::DeepLClient::get_spoken_terms_entries).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct SpokenTerms {
    /// The spoken terms collection ID.
    pub spoken_terms_id: String,
    /// The collection name.
    pub name: String,
    /// When the collection was created.
    pub creation_time: DateTime<Utc>,
    /// The collection's term lists, one per language.
    pub term_lists: Vec<SpokenTermsList>,
}

#[derive(Deserialize)]
pub(crate) struct SpokenTermsCollectionList {
    pub spoken_terms: Vec<SpokenTerms>,
}

#[derive(Deserialize)]
pub(crate) struct SpokenTermsEntriesWire {
    pub lang: String,
    pub entries: String,
}

impl From<SpokenTermsEntriesWire> for SpokenTermsEntries {
    /// Split the newline-separated terms, dropping empty lines.
    fn from(wire: SpokenTermsEntriesWire) -> Self {
        Self::new(
            wire.lang,
            wire.entries.split('\n').filter(|t| !t.is_empty()),
        )
    }
}

/// A translation memory's metadata, as returned by
/// [`get_translation_memory`](crate::DeepLClient::get_translation_memory) and
/// [`list_translation_memories`](crate::DeepLClient::list_translation_memories).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct TranslationMemoryInfo {
    /// The translation memory ID (the `translation_memory_id` used by
    /// `translate_text`).
    pub translation_memory_id: String,
    /// The human-readable name.
    pub name: String,
    /// The single source language.
    pub source_language: String,
    /// The target languages the memory covers.
    pub target_languages: Vec<String>,
    /// The number of segments stored.
    pub segment_count: u32,
    /// When the translation memory was created.
    #[serde(default)]
    pub creation_time: Option<DateTime<Utc>>,
    /// When the translation memory was last updated.
    #[serde(default)]
    pub updated_time: Option<DateTime<Utc>>,
}

#[derive(Deserialize)]
pub(crate) struct TranslationMemoryList {
    pub translation_memories: Vec<TranslationMemoryInfo>,
}

/// The translation of a [`TranslationMemorySegment`] into one target
/// language.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct TranslationMemoryTargetSegment {
    /// The target segment ID.
    pub target_segment_id: String,
    /// The language of the translation.
    pub target_language: String,
    /// The translated text.
    pub target_text: String,
    /// When the target segment was created.
    #[serde(default)]
    pub creation_time: Option<DateTime<Utc>>,
    /// When the target segment was last updated.
    #[serde(default)]
    pub updated_time: Option<DateTime<Utc>>,
    /// When the target segment was last used in a translation.
    #[serde(default)]
    pub last_used_time: Option<DateTime<Utc>>,
}

/// A source segment of a translation memory with its translations.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct TranslationMemorySegment {
    /// The source segment ID.
    pub source_segment_id: String,
    /// The source text.
    pub source_text: String,
    /// The translations, one per target language.
    pub targets: Vec<TranslationMemoryTargetSegment>,
    /// When the source segment was created.
    #[serde(default)]
    pub creation_time: Option<DateTime<Utc>>,
    /// When the source segment was last updated.
    #[serde(default)]
    pub updated_time: Option<DateTime<Utc>>,
    /// When the source segment was last used in a translation.
    #[serde(default)]
    pub last_used_time: Option<DateTime<Utc>>,
}

/// One page of the segments of a translation memory, as returned by
/// [`list_translation_memory_segments`](crate::DeepLClient::list_translation_memory_segments).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct TranslationMemorySegments {
    /// The segments on this page.
    pub segments: Vec<TranslationMemorySegment>,
    /// The number of segments in the whole translation memory; not reduced by
    /// `filter_text`.
    pub segment_count: u32,
    /// The cursor of the next page, to pass to
    /// [`page_cursor`](crate::ListTranslationMemorySegments::page_cursor);
    /// `None` on the last page.
    #[serde(default)]
    pub next_page_cursor: Option<String>,
}

/// A created translation memory import job, as returned by
/// [`create_translation_memory_import`](crate::DeepLClient::create_translation_memory_import).
/// Upload the file to `upload_url`, then poll the job.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct TranslationMemoryImport {
    /// The import job ID.
    pub job_id: String,
    /// The pre-signed storage URL to `PUT` the file to. Send no DeepL
    /// `Authorization` header to it.
    pub upload_url: String,
    /// When `upload_url` stops accepting the upload.
    #[serde(default)]
    pub expires_at: Option<DateTime<Utc>>,
}

/// A translation memory export job, as returned by
/// [`create_translation_memory_export`](crate::DeepLClient::create_translation_memory_export).
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct TranslationMemoryExport {
    /// The export job ID.
    pub job_id: String,
    /// The ID of the exported translation memory.
    pub translation_memory_id: Option<String>,
    /// Whether the API reused a recent export of the same translation memory
    /// (HTTP 200) instead of starting a new one (HTTP 202).
    pub reused_existing: bool,
}

/// Wire shape of the `parameters` object of translation memory jobs.
#[derive(Deserialize, Default)]
pub(crate) struct TranslationMemoryJobParameters {
    #[serde(default)]
    pub translation_memory_id: Option<String>,
    #[serde(default)]
    pub display_name: Option<String>,
}

/// Wire shape of `POST /v3/translation_memories/{id}/export`.
#[derive(Deserialize)]
pub(crate) struct TranslationMemoryExportWire {
    pub job_id: String,
    #[serde(default)]
    pub parameters: Option<TranslationMemoryJobParameters>,
}

open_enum! {
    /// The state of a translation memory job.
    pub enum TranslationMemoryJobStatus {
        /// The job exists, but its file has not been uploaded yet (import
        /// only).
        AwaitingInput => "awaiting_input",
        /// The file was received and is being processed.
        Processing => "processing",
        /// The job finished successfully.
        Completed => "completed",
        /// The job failed; see [`TranslationMemoryJobResult::error_message`].
        Failed => "failed",
        /// The job is too old to act on; create a new one.
        Expired => "expired",
    }
}

/// The status of a translation memory job and, once it finishes, its output.
/// The API's nested `status_metadata` and `error` objects are flattened into
/// `required_action` and `error_message`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(from = "TranslationMemoryJobResultWire")]
#[non_exhaustive]
pub struct TranslationMemoryJobResult {
    /// The job's state.
    pub status: TranslationMemoryJobStatus,
    /// What the job is waiting for, when it needs the caller to act.
    pub required_action: Option<String>,
    /// The short-lived URL of the exported file (completed export jobs).
    pub download_url: Option<String>,
    /// When `download_url` stops working.
    pub expires_at: Option<DateTime<Utc>>,
    /// Why the job failed.
    pub error_message: Option<String>,
    /// The ID of the created translation memory (completed import jobs).
    pub translation_memory_id: Option<String>,
    /// How many segments of the imported file were not imported (completed
    /// import jobs).
    pub skipped_segment_count: Option<u64>,
}

#[derive(Deserialize)]
struct TranslationMemoryJobResultWire {
    status: TranslationMemoryJobStatus,
    #[serde(default)]
    status_metadata: Option<StatusMetadataWire>,
    #[serde(default)]
    download_url: Option<String>,
    #[serde(default)]
    expires_at: Option<DateTime<Utc>>,
    #[serde(default)]
    error: Option<ErrorWire>,
    #[serde(default)]
    translation_memory_id: Option<String>,
    #[serde(default)]
    skipped_segment_count: Option<u64>,
}

#[derive(Deserialize)]
struct StatusMetadataWire {
    #[serde(default)]
    required_action: Option<String>,
}

#[derive(Deserialize)]
struct ErrorWire {
    #[serde(default)]
    message: Option<String>,
}

impl From<TranslationMemoryJobResultWire> for TranslationMemoryJobResult {
    fn from(w: TranslationMemoryJobResultWire) -> Self {
        Self {
            status: w.status,
            required_action: w.status_metadata.and_then(|m| m.required_action),
            download_url: w.download_url,
            expires_at: w.expires_at,
            error_message: w.error.and_then(|e| e.message),
            translation_memory_id: w.translation_memory_id,
            skipped_segment_count: w.skipped_segment_count,
        }
    }
}

/// A translation memory import or export job, as returned by
/// [`get_translation_memory_job`](crate::DeepLClient::get_translation_memory_job).
/// The API's nested `parameters` and `source_file` objects are flattened.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(from = "TranslationMemoryJobWire")]
#[non_exhaustive]
pub struct TranslationMemoryJob {
    /// The job ID.
    pub job_id: String,
    /// `"import"` or `"export"`.
    pub operation: String,
    /// The product the job belongs to (`"translation_memory"`).
    pub product: String,
    /// The job's outcome; the API returns exactly one entry. See
    /// [`result`](Self::result).
    pub results: Vec<TranslationMemoryJobResult>,
    /// When the job was created.
    pub creation_time: DateTime<Utc>,
    /// When the job last changed state.
    pub updated_time: DateTime<Utc>,
    /// The exported translation memory (export jobs).
    pub translation_memory_id: Option<String>,
    /// The name given to the imported translation memory (import jobs).
    pub display_name: Option<String>,
    /// The content type declared for the imported file (import jobs).
    pub source_content_type: Option<String>,
    /// The size in bytes declared for the imported file (import jobs).
    pub source_content_length: Option<u64>,
}

impl TranslationMemoryJob {
    /// The entry of [`results`](Self::results), if any.
    #[must_use]
    pub fn result(&self) -> Option<&TranslationMemoryJobResult> {
        self.results.first()
    }

    /// The status of [`result`](Self::result), if any.
    #[must_use]
    pub fn status(&self) -> Option<&TranslationMemoryJobStatus> {
        self.result().map(|r| &r.status)
    }

    /// Whether the job has not failed: true unless the status is
    /// [`Failed`](TranslationMemoryJobStatus::Failed) or
    /// [`Expired`](TranslationMemoryJobStatus::Expired), so also while it is
    /// awaiting input or processing.
    #[must_use]
    pub fn ok(&self) -> bool {
        !matches!(
            self.status(),
            Some(TranslationMemoryJobStatus::Failed | TranslationMemoryJobStatus::Expired)
        )
    }

    /// Whether the job succeeded: the status is
    /// [`Completed`](TranslationMemoryJobStatus::Completed).
    #[must_use]
    pub fn done(&self) -> bool {
        self.status() == Some(&TranslationMemoryJobStatus::Completed)
    }
}

#[derive(Deserialize)]
struct TranslationMemoryJobWire {
    job_id: String,
    operation: String,
    product: String,
    results: Vec<TranslationMemoryJobResult>,
    creation_time: DateTime<Utc>,
    updated_time: DateTime<Utc>,
    #[serde(default)]
    parameters: Option<TranslationMemoryJobParameters>,
    #[serde(default)]
    source_file: Option<SourceFileWire>,
}

#[derive(Deserialize)]
struct SourceFileWire {
    #[serde(default)]
    content_type: Option<String>,
    #[serde(default)]
    content_length: Option<u64>,
}

impl From<TranslationMemoryJobWire> for TranslationMemoryJob {
    fn from(w: TranslationMemoryJobWire) -> Self {
        let parameters = w.parameters.unwrap_or_default();
        let (source_content_type, source_content_length) = match w.source_file {
            Some(f) => (f.content_type, f.content_length),
            None => (None, None),
        };
        Self {
            job_id: w.job_id,
            operation: w.operation,
            product: w.product,
            results: w.results,
            creation_time: w.creation_time,
            updated_time: w.updated_time,
            translation_memory_id: parameters.translation_memory_id,
            display_name: parameters.display_name,
            source_content_type,
            source_content_length,
        }
    }
}

/// An example document's metadata, as returned by
/// [`get_example_document`](crate::DeepLClient::get_example_document) and
/// [`list_example_documents`](crate::DeepLClient::list_example_documents).
/// The content of an example document cannot be read back.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct ExampleDocumentInfo {
    /// The example document ID.
    pub example_document_id: String,
    /// The human-readable name.
    pub name: String,
    /// The language of the document, detected during import; it applies to
    /// translations into this language.
    pub source_language: String,
    /// When the example document was created.
    pub creation_time: DateTime<Utc>,
}

#[derive(Deserialize)]
pub(crate) struct ExampleDocumentList {
    pub example_documents: Vec<ExampleDocumentInfo>,
}

/// A created example document import job, as returned by
/// [`create_example_document_import`](crate::DeepLClient::create_example_document_import).
/// Upload the file to `upload_url`, then poll the job.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct ExampleDocumentImport {
    /// The import job ID.
    pub job_id: String,
    /// The pre-signed storage URL to `PUT` the file to. Send no DeepL
    /// `Authorization` header to it.
    pub upload_url: String,
    /// When `upload_url` stops accepting the upload.
    #[serde(default)]
    pub expires_at: Option<DateTime<Utc>>,
}

open_enum! {
    /// The state of an example document import job.
    pub enum ExampleDocumentJobStatus {
        /// The job exists, but its file has not been uploaded yet.
        AwaitingInput => "awaiting_input",
        /// The file was received and is being processed.
        Processing => "processing",
        /// The job finished successfully.
        Completed => "completed",
        /// The job failed; see [`ExampleDocumentJobResult::error_message`].
        Failed => "failed",
        /// The upload URL expired before a file was uploaded; create a new
        /// job.
        Expired => "expired",
    }
}

/// The status of an example document import job and, once it finishes, its
/// output. The API's nested `status_metadata` and `error` objects are
/// flattened into `required_action` and `error_message`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(from = "ExampleDocumentJobResultWire")]
#[non_exhaustive]
pub struct ExampleDocumentJobResult {
    /// The job's state.
    pub status: ExampleDocumentJobStatus,
    /// What the job is waiting for, when it needs the caller to act.
    pub required_action: Option<String>,
    /// Why the job failed.
    pub error_message: Option<String>,
    /// The ID of the created example document (completed jobs).
    pub example_document_id: Option<String>,
    /// How many passages of the document were not stored (completed jobs). A
    /// non-zero value does not mean the import failed.
    pub skipped_chunk_count: Option<u64>,
}

#[derive(Deserialize)]
struct ExampleDocumentJobResultWire {
    status: ExampleDocumentJobStatus,
    #[serde(default)]
    status_metadata: Option<StatusMetadataWire>,
    #[serde(default)]
    error: Option<ErrorWire>,
    #[serde(default)]
    example_document_id: Option<String>,
    #[serde(default)]
    skipped_chunk_count: Option<u64>,
}

impl From<ExampleDocumentJobResultWire> for ExampleDocumentJobResult {
    fn from(w: ExampleDocumentJobResultWire) -> Self {
        Self {
            status: w.status,
            required_action: w.status_metadata.and_then(|m| m.required_action),
            error_message: w.error.and_then(|e| e.message),
            example_document_id: w.example_document_id,
            skipped_chunk_count: w.skipped_chunk_count,
        }
    }
}

/// An example document import job, as returned by
/// [`get_example_document_job`](crate::DeepLClient::get_example_document_job).
/// The API's nested `parameters` and `source_file` objects are flattened.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(from = "ExampleDocumentJobWire")]
#[non_exhaustive]
pub struct ExampleDocumentJob {
    /// The job ID.
    pub job_id: String,
    /// `"import"`.
    pub operation: String,
    /// The product the job belongs to (`"example_document"`).
    pub product: String,
    /// The job's outcome; the API returns exactly one entry. See
    /// [`result`](Self::result).
    pub results: Vec<ExampleDocumentJobResult>,
    /// When the job was created.
    pub creation_time: DateTime<Utc>,
    /// When the job last changed state.
    pub updated_time: DateTime<Utc>,
    /// The name given to the imported example document.
    pub display_name: Option<String>,
    /// The content type declared for the imported file; empty if none was
    /// declared.
    pub source_content_type: Option<String>,
    /// The size in bytes declared for the imported file.
    pub source_content_length: Option<u64>,
}

impl ExampleDocumentJob {
    /// The entry of [`results`](Self::results), if any.
    #[must_use]
    pub fn result(&self) -> Option<&ExampleDocumentJobResult> {
        self.results.first()
    }

    /// The status of [`result`](Self::result), if any.
    #[must_use]
    pub fn status(&self) -> Option<&ExampleDocumentJobStatus> {
        self.result().map(|r| &r.status)
    }

    /// Whether the job has not failed: true unless the status is
    /// [`Failed`](ExampleDocumentJobStatus::Failed) or
    /// [`Expired`](ExampleDocumentJobStatus::Expired), so also while it is
    /// awaiting input or processing.
    #[must_use]
    pub fn ok(&self) -> bool {
        !matches!(
            self.status(),
            Some(ExampleDocumentJobStatus::Failed | ExampleDocumentJobStatus::Expired)
        )
    }

    /// Whether the job succeeded: the status is
    /// [`Completed`](ExampleDocumentJobStatus::Completed).
    #[must_use]
    pub fn done(&self) -> bool {
        self.status() == Some(&ExampleDocumentJobStatus::Completed)
    }
}

#[derive(Deserialize, Default)]
struct ExampleDocumentJobParameters {
    #[serde(default)]
    display_name: Option<String>,
}

#[derive(Deserialize)]
struct ExampleDocumentJobWire {
    job_id: String,
    operation: String,
    product: String,
    results: Vec<ExampleDocumentJobResult>,
    creation_time: DateTime<Utc>,
    updated_time: DateTime<Utc>,
    #[serde(default)]
    parameters: Option<ExampleDocumentJobParameters>,
    #[serde(default)]
    source_file: Option<SourceFileWire>,
}

impl From<ExampleDocumentJobWire> for ExampleDocumentJob {
    fn from(w: ExampleDocumentJobWire) -> Self {
        let (source_content_type, source_content_length) = match w.source_file {
            Some(f) => (f.content_type, f.content_length),
            None => (None, None),
        };
        Self {
            job_id: w.job_id,
            operation: w.operation,
            product: w.product,
            results: w.results,
            creation_time: w.creation_time,
            updated_time: w.updated_time,
            display_name: w.parameters.unwrap_or_default().display_name,
            source_content_type,
            source_content_length,
        }
    }
}

/// Identifies an in-progress document translation. Both fields are needed to
/// poll status or download the result; the key is returned only once (at
/// upload), so it is retained in [`crate::Error::DocumentTranslation`] on failure for
/// recovery.
///
/// `document_key` is a bearer credential (it authorizes downloading the
/// translated document), so [`Debug`] redacts it — it never appears in logs or
/// error output even though [`crate::Error`] derives `Debug`.
#[derive(Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct DocumentHandle {
    /// The server-assigned document ID.
    pub document_id: String,
    /// The document key, required (with the ID) to poll and download.
    pub document_key: String,
}

impl DocumentHandle {
    /// A handle from a stored document ID and key, to check or download a
    /// translation uploaded earlier.
    pub fn new(document_id: impl Into<String>, document_key: impl Into<String>) -> Self {
        Self {
            document_id: document_id.into(),
            document_key: document_key.into(),
        }
    }
}

impl std::fmt::Debug for DocumentHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DocumentHandle")
            .field("document_id", &self.document_id)
            .field("document_key", &"<redacted>")
            .finish()
    }
}

open_enum! {
    /// The lifecycle state of a document translation.
    pub enum DocumentStatusCode {
        /// Accepted, not yet started.
        Queued => "queued",
        /// In progress.
        Translating => "translating",
        /// Finished; the result can be downloaded.
        Done => "done",
        /// Failed; see [`DocumentStatus::error_message`].
        Error => "error",
    }
}

/// A document-status response from `POST /v2/document/{id}`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct DocumentStatus {
    /// The ID of the document.
    pub document_id: String,
    /// The current lifecycle state.
    pub status: DocumentStatusCode,
    /// Estimated seconds until completion, when translating.
    #[serde(default)]
    pub seconds_remaining: Option<u32>,
    /// Characters billed, present once done.
    #[serde(default)]
    pub billed_characters: Option<u64>,
    /// The failure reason, present when `status` is [`DocumentStatusCode::Error`].
    #[serde(default)]
    pub error_message: Option<String>,
}

impl DocumentStatus {
    /// Whether the translation has not failed: true unless the status is
    /// [`DocumentStatusCode::Error`], so also while queued or translating.
    #[must_use]
    pub fn ok(&self) -> bool {
        self.status != DocumentStatusCode::Error
    }

    /// Whether the translation succeeded: the status is
    /// [`DocumentStatusCode::Done`].
    #[must_use]
    pub fn done(&self) -> bool {
        self.status == DocumentStatusCode::Done
    }
}

/// Consumption against a single usage limit (characters or minutes).
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct UsageDetail {
    /// Amount used in the current billing period.
    pub count: u64,
    /// The limit for the current billing period.
    pub limit: u64,
}

impl UsageDetail {
    /// Whether usage has reached or exceeded the limit (`count >= limit`).
    /// The API does not send this flag; it is computed here.
    #[must_use]
    pub fn limit_reached(&self) -> bool {
        self.count >= self.limit
    }
}

/// Usage of one product in the current billing period, from the `products`
/// list of `GET /v2/usage`. Every field is optional in the API.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct UsageProduct {
    /// The product, e.g. `"translate"`, `"write"`, `"speechToText"`. A plain
    /// string: the API may add values.
    pub product_type: Option<String>,
    /// The unit the product is billed in, e.g. `"characters"` or `"minutes"`.
    pub billing_unit: Option<String>,
    /// Units used by this API key.
    pub api_key_unit_count: Option<u64>,
    /// Units used by the whole account.
    pub account_unit_count: Option<u64>,
}

/// Account usage for the current billing period, from `GET /v2/usage`.
///
/// The API's flat `*_count`/`*_limit` pairs are grouped into
/// [`UsageDetail`]s. A detail is present only when the API returns both its
/// count and its limit; fields the account does not have are `None`.
/// `start_time` and `end_time` are `None` when missing or not a valid
/// RFC 3339 time; the rest of the usage is still returned.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Usage {
    /// Account-wide characters (translate and write).
    pub character: Option<UsageDetail>,
    /// Characters of this API key (translate and write).
    pub api_key_character: Option<UsageDetail>,
    /// Speech-to-text minutes.
    pub speech_to_text_minutes: Option<UsageDetail>,
    /// Speech-to-speech minutes.
    pub speech_to_speech_minutes: Option<UsageDetail>,
    /// Usage per product.
    pub products: Option<Vec<UsageProduct>>,
    /// Start of the current billing period.
    pub start_time: Option<DateTime<Utc>>,
    /// End of the current billing period.
    pub end_time: Option<DateTime<Utc>>,
}

impl Usage {
    /// Whether `character` or `api_key_character` has reached its limit.
    /// Absent details and the speech minutes are not considered.
    #[must_use]
    pub fn any_character_limit_reached(&self) -> bool {
        [&self.character, &self.api_key_character]
            .into_iter()
            .flatten()
            .any(|d| d.limit_reached())
    }
}

/// Flat wire shape of `GET /v2/usage`; grouped into [`Usage`] on deserialize.
#[derive(Deserialize)]
struct UsageWire {
    character_count: Option<u64>,
    character_limit: Option<u64>,
    api_key_character_count: Option<u64>,
    api_key_character_limit: Option<u64>,
    speech_to_text_minutes_count: Option<u64>,
    speech_to_text_minutes_limit: Option<u64>,
    speech_to_speech_minutes_count: Option<u64>,
    speech_to_speech_minutes_limit: Option<u64>,
    products: Option<Vec<UsageProduct>>,
    #[serde(default, deserialize_with = "lenient_time")]
    start_time: Option<DateTime<Utc>>,
    #[serde(default, deserialize_with = "lenient_time")]
    end_time: Option<DateTime<Utc>>,
}

/// Reads an RFC 3339 time; a missing, non-string or unparseable value is
/// `None` instead of failing the whole response (B8: usage is parsed
/// tolerantly).
fn lenient_time<'de, D>(deserializer: D) -> Result<Option<DateTime<Utc>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(value
        .as_str()
        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
        .map(|t| t.with_timezone(&Utc)))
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
            api_key_character: usage_detail(w.api_key_character_count, w.api_key_character_limit),
            speech_to_text_minutes: usage_detail(
                w.speech_to_text_minutes_count,
                w.speech_to_text_minutes_limit,
            ),
            speech_to_speech_minutes: usage_detail(
                w.speech_to_speech_minutes_count,
                w.speech_to_speech_minutes_limit,
            ),
            products: w.products,
            start_time: w.start_time,
            end_time: w.end_time,
        })
    }
}

macro_rules! resource_ref {
    (
        $(#[$meta:meta])*
        pub struct $name:ident;
        $( $resource:ty => $field:ident ),*
    ) => {
        $(#[$meta])*
        #[derive(Debug, Clone, PartialEq, Eq, Hash)]
        pub struct $name(pub(crate) String);

        impl From<&str> for $name {
            fn from(id: &str) -> Self {
                Self(id.to_string())
            }
        }

        impl From<String> for $name {
            fn from(id: String) -> Self {
                Self(id)
            }
        }

        $(
            impl From<&$resource> for $name {
                fn from(resource: &$resource) -> Self {
                    Self(resource.$field.clone())
                }
            }
        )*
    };
}

resource_ref! {
    /// A multilingual glossary, by ID or as a [`MultilingualGlossaryInfo`].
    /// Methods and options that take one accept
    /// `impl Into<MultilingualGlossaryRef>`.
    pub struct MultilingualGlossaryRef;
    MultilingualGlossaryInfo => glossary_id
}

resource_ref! {
    /// A style rule list, by ID or as a [`StyleRuleInfo`]. Methods and
    /// options that take one accept `impl Into<StyleRuleRef>`.
    pub struct StyleRuleRef;
    StyleRuleInfo => style_id
}

resource_ref! {
    /// A custom instruction of a style rule list, by ID or as a
    /// [`CustomInstruction`]. Methods that take one accept
    /// `impl Into<CustomInstructionRef>`.
    pub struct CustomInstructionRef;
    CustomInstruction => id
}

resource_ref! {
    /// A style profile, by ID or as a [`StyleProfile`]. Methods and options
    /// that take one accept `impl Into<StyleProfileRef>`.
    pub struct StyleProfileRef;
    StyleProfile => style_profile_id
}

resource_ref! {
    /// A translation memory, by ID or as a [`TranslationMemoryInfo`]. Methods and
    /// options that take one accept `impl Into<TranslationMemoryRef>`.
    pub struct TranslationMemoryRef;
    TranslationMemoryInfo => translation_memory_id
}

resource_ref! {
    /// An example document, by ID or as an [`ExampleDocumentInfo`]. Methods
    /// and options that take one accept `impl Into<ExampleDocumentRef>`.
    pub struct ExampleDocumentRef;
    ExampleDocumentInfo => example_document_id
}

resource_ref! {
    /// An example document import job, by ID or as an
    /// [`ExampleDocumentJob`]. Methods that take one accept
    /// `impl Into<ExampleDocumentJobRef>`.
    pub struct ExampleDocumentJobRef;
    ExampleDocumentJob => job_id
}

resource_ref! {
    /// The upload URL of an example document import, as the URL or as an
    /// [`ExampleDocumentImport`]. Methods that take one accept
    /// `impl Into<ExampleDocumentImportRef>`.
    pub struct ExampleDocumentImportRef;
    ExampleDocumentImport => upload_url
}

resource_ref! {
    /// A translation memory job, by ID or as a [`TranslationMemoryJob`].
    /// Methods that take one accept `impl Into<TranslationMemoryJobRef>`.
    pub struct TranslationMemoryJobRef;
    TranslationMemoryJob => job_id
}

resource_ref! {
    /// The upload URL of a translation memory import, as the URL or as a
    /// [`TranslationMemoryImport`]. Methods that take one accept
    /// `impl Into<TranslationMemoryImportRef>`.
    pub struct TranslationMemoryImportRef;
    TranslationMemoryImport => upload_url
}

resource_ref! {
    /// A spoken terms collection, by ID or as a [`SpokenTerms`]. Methods that
    /// take one accept `impl Into<SpokenTermsRef>`.
    pub struct SpokenTermsRef;
    SpokenTerms => spoken_terms_id
}

resource_ref! {
    /// A developer key, by key ID or as a [`DeveloperKey`]. Admin methods that
    /// take one accept `impl Into<DeveloperKeyRef>`.
    pub struct DeveloperKeyRef;
    DeveloperKey => key_id
}

/// Reads an Admin API time. The API sends some times without a zone
/// (`2025-09-29T00:00:00`); those are UTC.
fn admin_time<'de, D>(deserializer: D) -> Result<Option<DateTime<Utc>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let Some(value) = Option::<String>::deserialize(deserializer)? else {
        return Ok(None);
    };
    if let Ok(time) = DateTime::parse_from_rfc3339(&value) {
        return Ok(Some(time.with_timezone(&Utc)));
    }
    chrono::NaiveDateTime::parse_from_str(&value, "%Y-%m-%dT%H:%M:%S%.f")
        .map(|time| Some(time.and_utc()))
        .map_err(|_| serde::de::Error::custom(format!("invalid time: {value:?}")))
}

/// The usage limits of a [`DeveloperKey`]. `None` means unlimited; `0` blocks
/// that usage.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct DeveloperKeyUsageLimits {
    /// Characters per monthly usage period (text and document translation and
    /// text improvement together).
    #[serde(default)]
    pub characters: Option<u64>,
    /// Speech-to-text milliseconds per monthly usage period.
    #[serde(default)]
    pub speech_to_text_milliseconds: Option<u64>,
    /// Speech-to-speech milliseconds per monthly usage period.
    #[serde(default)]
    pub speech_to_speech_milliseconds: Option<u64>,
}

/// The usage limits to change with
/// [`DeepLAdminClient::set_developer_key_usage_limits`](crate::DeepLAdminClient::set_developer_key_usage_limits).
///
/// Each field has three states: `None` is not sent (the limit is unchanged),
/// `Some(None)` is sent as `null` (unlimited), `Some(Some(n))` sets the limit
/// to `n` (`0` blocks that usage).
///
/// ```
/// let limits = deepl::DeveloperKeyUsageLimitsUpdate::new()
///     .characters(Some(5000))
///     .speech_to_text_milliseconds(None); // unlimited
/// assert_eq!(limits.characters, Some(Some(5000)));
/// assert_eq!(limits.speech_to_text_milliseconds, Some(None));
/// assert_eq!(limits.speech_to_speech_milliseconds, None); // unchanged
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct DeveloperKeyUsageLimitsUpdate {
    /// Characters per monthly usage period.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub characters: Option<Option<u64>>,
    /// Speech-to-text milliseconds per monthly usage period.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub speech_to_text_milliseconds: Option<Option<u64>>,
    /// Speech-to-speech milliseconds per monthly usage period.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub speech_to_speech_milliseconds: Option<Option<u64>>,
}

impl DeveloperKeyUsageLimitsUpdate {
    /// An update that changes nothing.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Set the character limit; `None` is unlimited.
    #[must_use]
    pub fn characters(mut self, limit: Option<u64>) -> Self {
        self.characters = Some(limit);
        self
    }

    /// Set the speech-to-text limit in milliseconds; `None` is unlimited.
    #[must_use]
    pub fn speech_to_text_milliseconds(mut self, limit: Option<u64>) -> Self {
        self.speech_to_text_milliseconds = Some(limit);
        self
    }

    /// Set the speech-to-speech limit in milliseconds; `None` is unlimited.
    #[must_use]
    pub fn speech_to_speech_milliseconds(mut self, limit: Option<u64>) -> Self {
        self.speech_to_speech_milliseconds = Some(limit);
        self
    }
}

/// A developer key of the organization, from the Admin API.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct DeveloperKey {
    /// The key ID, which the admin methods take to address the key.
    pub key_id: String,
    /// The label, if the key has one.
    #[serde(default)]
    pub label: Option<String>,
    /// When the key was created.
    #[serde(default, deserialize_with = "admin_time")]
    pub creation_time: Option<DateTime<Utc>>,
    /// When the key was deactivated; `None` while it is active.
    #[serde(default, deserialize_with = "admin_time")]
    pub deactivated_time: Option<DateTime<Utc>>,
    /// Whether the key is deactivated. Deactivation is permanent.
    pub is_deactivated: bool,
    /// The key's usage limits, if the API returned them.
    #[serde(default)]
    pub usage_limits: Option<DeveloperKeyUsageLimits>,
}

open_enum! {
    /// How [`DeepLAdminClient::get_usage_analytics`](crate::DeepLAdminClient::get_usage_analytics)
    /// groups the usage (the `group_by` parameter), echoed in
    /// [`AdminUsageReport::group_by`].
    pub enum AdminUsageGroupBy {
        /// Per developer key, in [`AdminUsageReport::key_usages`].
        Key => "key",
        /// Per developer key and day, in [`AdminUsageReport::key_and_day_usages`].
        /// The API echoes it as `keyAndDay`, which reads as this variant too.
        KeyAndDay => "key_and_day" | "keyAndDay",
    }
}

open_enum! {
    /// How custom tag and language pair usage is aggregated (the
    /// `aggregate_by` parameter), echoed in the report.
    pub enum CustomTagUsageAggregateBy {
        /// Over the whole date range (the API default).
        Period => "period",
        /// Per UTC day.
        Day => "day",
    }
}

open_enum! {
    /// How language pair usage is grouped (the `group_by` parameter), echoed
    /// in [`LanguagePairUsageReport::group_by`].
    pub enum LanguagePairUsageGroupBy {
        /// Per developer key.
        Key => "key",
    }
}

/// Usage per category in an [`AdminUsageReport`] or a
/// [`LanguagePairUsageReport`].
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct AdminUsageBreakdown {
    /// All characters (text and document translation and text improvement).
    pub total_characters: u64,
    /// Characters of text translation.
    pub text_translation_characters: u64,
    /// Characters of document translation.
    pub document_translation_characters: u64,
    /// Characters of text improvement.
    pub text_improvement_characters: u64,
    /// Speech-to-text minutes.
    pub speech_to_text_minutes: f64,
    /// Speech-to-speech minutes, if the API returned them.
    #[serde(default)]
    pub speech_to_speech_minutes: Option<f64>,
}

/// The usage of one developer key, and of one day with
/// [`AdminUsageGroupBy::KeyAndDay`].
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct KeyUsage {
    /// The masked API key.
    pub api_key: String,
    /// The key's label, if it has one.
    #[serde(default)]
    pub api_key_label: Option<String>,
    /// The usage.
    pub usage: AdminUsageBreakdown,
    /// UTC midnight of the day; only with [`AdminUsageGroupBy::KeyAndDay`].
    #[serde(default, deserialize_with = "admin_time")]
    pub usage_date: Option<DateTime<Utc>>,
}

/// The organization's usage in a date range, from
/// [`DeepLAdminClient::get_usage_analytics`](crate::DeepLAdminClient::get_usage_analytics).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct AdminUsageReport {
    /// The usage of the whole range, if the API returned it.
    #[serde(default)]
    pub total_usage: Option<AdminUsageBreakdown>,
    /// UTC midnight of the first day.
    #[serde(default, deserialize_with = "admin_time")]
    pub start_date: Option<DateTime<Utc>>,
    /// UTC midnight of the last day.
    #[serde(default, deserialize_with = "admin_time")]
    pub end_date: Option<DateTime<Utc>>,
    /// The grouping, if the request had one.
    #[serde(default)]
    pub group_by: Option<AdminUsageGroupBy>,
    /// The usage per key; empty unless grouped by [`AdminUsageGroupBy::Key`].
    #[serde(default)]
    pub key_usages: Vec<KeyUsage>,
    /// The usage per key and day; empty unless grouped by
    /// [`AdminUsageGroupBy::KeyAndDay`].
    #[serde(default)]
    pub key_and_day_usages: Vec<KeyUsage>,
}

#[derive(Deserialize)]
pub(crate) struct AdminUsageReportWire {
    pub usage_report: AdminUsageReport,
}

/// Usage per category of one custom tag.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct CustomTagUsageBreakdown {
    /// All characters (text translation and text improvement).
    pub total_characters: u64,
    /// Characters of text translation.
    pub text_translation_characters: u64,
    /// Characters of text improvement.
    pub text_improvement_characters: u64,
    /// Speech-to-text minutes.
    pub speech_to_text_minutes: f64,
    /// Speech-to-speech minutes, if the API returned them.
    #[serde(default)]
    pub speech_to_speech_minutes: Option<f64>,
}

/// The usage of one custom tag, and of one day with
/// [`CustomTagUsageAggregateBy::Day`].
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct CustomTagUsage {
    /// The custom tag.
    pub custom_tag: String,
    /// The usage.
    pub breakdown: CustomTagUsageBreakdown,
    /// UTC midnight of the day; only with [`CustomTagUsageAggregateBy::Day`].
    #[serde(default, deserialize_with = "admin_time")]
    pub usage_date: Option<DateTime<Utc>>,
}

/// One page of usage per custom tag, from
/// [`DeepLAdminClient::get_custom_tag_usage_analytics`](crate::DeepLAdminClient::get_custom_tag_usage_analytics).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct CustomTagUsageReport {
    /// The aggregation, if the API returned it.
    #[serde(default)]
    pub aggregate_by: Option<CustomTagUsageAggregateBy>,
    /// UTC midnight of the first day.
    #[serde(default, deserialize_with = "admin_time")]
    pub start_date: Option<DateTime<Utc>>,
    /// UTC midnight of the last day.
    #[serde(default, deserialize_with = "admin_time")]
    pub end_date: Option<DateTime<Utc>>,
    /// The page to request next; `None` on the last page.
    #[serde(default)]
    pub next_page: Option<u32>,
    /// The usage entries of this page.
    pub usage: Vec<CustomTagUsage>,
}

#[derive(Deserialize)]
pub(crate) struct CustomTagUsageReportWire {
    pub custom_tag_usage_report: CustomTagUsageReport,
}

/// The usage of one language pair, and of one key or day depending on the
/// request.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct LanguagePairUsage {
    /// The source language, as the API sends it.
    pub source_language: String,
    /// The target language, as the API sends it.
    pub target_language: String,
    /// The masked API key; only with [`LanguagePairUsageGroupBy::Key`]. `-`
    /// for keys no longer on the account.
    #[serde(default)]
    pub api_key: Option<String>,
    /// The key's label; only with [`LanguagePairUsageGroupBy::Key`].
    /// `unknown` for keys no longer on the account.
    #[serde(default)]
    pub api_key_label: Option<String>,
    /// UTC midnight of the day; only with [`CustomTagUsageAggregateBy::Day`].
    #[serde(default, deserialize_with = "admin_time")]
    pub usage_date: Option<DateTime<Utc>>,
    /// The usage.
    pub usage: AdminUsageBreakdown,
}

/// One page of usage per language pair, from
/// [`DeepLAdminClient::get_language_pair_usage_analytics`](crate::DeepLAdminClient::get_language_pair_usage_analytics).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct LanguagePairUsageReport {
    /// The grouping; empty when the request had none.
    #[serde(default)]
    pub group_by: Vec<LanguagePairUsageGroupBy>,
    /// The aggregation, if the API returned it.
    #[serde(default)]
    pub aggregate_by: Option<CustomTagUsageAggregateBy>,
    /// UTC midnight of the first day.
    #[serde(default, deserialize_with = "admin_time")]
    pub start_date: Option<DateTime<Utc>>,
    /// UTC midnight of the last day.
    #[serde(default, deserialize_with = "admin_time")]
    pub end_date: Option<DateTime<Utc>>,
    /// The page to request next; `None` on the last page.
    #[serde(default)]
    pub next_page: Option<u32>,
    /// The usage entries of this page; empty for accounts without language
    /// pair data.
    #[serde(default)]
    pub language_pair_usages: Vec<LanguagePairUsage>,
}

#[derive(Deserialize)]
pub(crate) struct LanguagePairUsageReportWire {
    pub language_pair_usage_report: LanguagePairUsageReport,
}

/// A date for the Admin API's usage reports, sent as `YYYY-MM-DD`.
///
/// Built from a [`chrono::NaiveDate`] (sent as is), a [`chrono::DateTime`] (sent
/// as its UTC date), a [`chrono::NaiveDateTime`] (read as UTC) or a
/// `YYYY-MM-DD` string. So local midnight in UTC+2 (`2026-10-20T00:00+02:00`)
/// is sent as `2026-10-19`. A string that is not a valid `YYYY-MM-DD` date
/// makes the request fail with [`Error::Argument`] before it is sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdminDate(Result<chrono::NaiveDate, String>);

impl AdminDate {
    /// The date as sent, or [`Error::Argument`] for an invalid string.
    pub(crate) fn to_wire(&self, name: &str) -> Result<String, Error> {
        match &self.0 {
            Ok(date) => Ok(date.format("%Y-%m-%d").to_string()),
            Err(text) => Err(Error::argument(format!(
                "{name} must be a date or a YYYY-MM-DD string, got {text:?}"
            ))),
        }
    }
}

impl From<chrono::NaiveDate> for AdminDate {
    fn from(date: chrono::NaiveDate) -> Self {
        Self(Ok(date))
    }
}

impl From<chrono::NaiveDateTime> for AdminDate {
    fn from(time: chrono::NaiveDateTime) -> Self {
        Self(Ok(time.date()))
    }
}

impl<Tz: chrono::TimeZone> From<DateTime<Tz>> for AdminDate {
    fn from(time: DateTime<Tz>) -> Self {
        Self(Ok(time.with_timezone(&Utc).date_naive()))
    }
}

impl From<&str> for AdminDate {
    fn from(text: &str) -> Self {
        let date = chrono::NaiveDate::parse_from_str(text, "%Y-%m-%d")
            .ok()
            .filter(|d| d.format("%Y-%m-%d").to_string() == text);
        Self(date.ok_or_else(|| text.to_string()))
    }
}

impl From<String> for AdminDate {
    fn from(text: String) -> Self {
        Self::from(text.as_str())
    }
}
