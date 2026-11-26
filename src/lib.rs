//! Idiomatic, async-first Rust client for the DeepL API.
//!
//! Currently supports client construction with Free/Pro endpoint
//! auto-detection, text translation with the full option set (formality, model,
//! tag handling, glossary, style, …), the read endpoints (languages, language
//! resources, usage, glossary languages), document translation, multilingual glossary
//! management, text improvement (write/rephrase), style rule lists, style
//! profiles, spoken terms, and translation memories (including TMX file import
//! and export).
//!
//! ```no_run
//! # async fn run() -> Result<(), deepl::Error> {
//! let client = deepl::DeepLClient::new("your-key:fx")?; // :fx => free endpoint
//! let out = client.translate_text("Hello, world!", "DE").send().await?;
//! println!("{}", out.text);
//! # Ok(())
//! # }
//! ```
#![warn(missing_docs)]

mod auth;
mod client;
mod error;
mod retry;
mod types;

pub use auth::is_free_account_auth_key;
pub use client::{
    CorrectText, CreateMultilingualGlossary, CreateMultilingualGlossaryFromCsv, CreateSpokenTerms,
    CreateStyleProfile, CreateStyleRule, CreateStyleRuleCustomInstruction,
    CreateTranslationMemoryImport, CustomInstructionInput, DeepLClient, DeepLClientBuilder,
    ExportTranslationMemoryToFilepath, GetAllStyleRules, GetLanguagesForResource,
    ImportTranslationMemoryFromFilepath, ListStyleProfiles, ListTranslationMemories,
    ListTranslationMemorySegments, RephraseText, ReplaceMultilingualGlossaryDictionary,
    ReplaceMultilingualGlossaryDictionaryFromCsv, ReplaceSpokenTermsList, TranslateDocument,
    TranslateDocumentUpload, TranslateDocumentWaitUntilDone, TranslateText,
    UpdateMultilingualGlossary, UpdateMultilingualGlossaryDictionary,
    UpdateMultilingualGlossaryDictionaryFromCsv, UpdateMultilingualGlossaryName, UpdateSpokenTerms,
    UpdateStyleProfile, UpdateStyleRuleConfiguredRules, UpdateStyleRuleCustomInstruction,
    UpdateStyleRuleName, UploadTranslationMemoryFile, WaitUntilTranslationMemoryJobDone,
};
pub use error::Error;
pub use retry::{Sleeper, TokioSleeper};
pub use types::{
    ConfiguredRules, CustomInstruction, CustomInstructionRef, DocumentHandle, DocumentStatus,
    DocumentStatusCode, Formality, GlossaryEntries, GlossaryLanguagePair, Language,
    LanguageFeature, LanguageInclude, LanguageResource, LanguageResourceName, LanguageSupport,
    ModelType, MultilingualGlossaryDictionaryEntries, MultilingualGlossaryDictionaryInfo,
    MultilingualGlossaryInfo, MultilingualGlossaryRef, ResourceFeature, SentenceSplittingMode,
    SpokenTerms, SpokenTermsEntries, SpokenTermsList, SpokenTermsRef, StyleProfile,
    StyleProfileRef, StyleRuleInfo, StyleRuleRef, TagHandlingMode, TagHandlingVersion, TextResult,
    TranslationMemoryExport, TranslationMemoryImport, TranslationMemoryImportRef,
    TranslationMemoryInfo, TranslationMemoryJob, TranslationMemoryJobRef,
    TranslationMemoryJobResult, TranslationMemoryJobStatus, TranslationMemoryRef,
    TranslationMemorySegment, TranslationMemorySegments, TranslationMemoryTargetSegment, Usage,
    UsageDetail, UsageProduct, WriteResult, WritingStyle, WritingTone,
};

/// Convenience result alias used throughout the crate.
pub type Result<T> = std::result::Result<T, Error>;
