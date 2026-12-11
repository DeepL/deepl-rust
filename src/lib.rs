//! Official Rust client library for the DeepL API.
//!
//! [`DeepLClient`] covers text translation, document translation, multilingual
//! glossaries, text improvement (rephrase and correct), languages and usage,
//! style rules, style profiles, spoken terms, translation memories
//! (including TMX file import and export) and example documents.
//! [`DeepLAdminClient`] covers the
//! Admin API: developer keys and usage analytics.
//!
//! ```no_run
//! # async fn run() -> Result<(), deepl::Error> {
//! let client = deepl::DeepLClient::new("your-key:fx")?; // :fx => free endpoint
//! let out = client.translate_text("Hello, world!", "DE").send().await?;
//! println!("{}", out.text);
//! # Ok(())
//! # }
//! ```
//!
//! Methods with options return a request builder: chain the options, then run
//! it with `.send().await`. Methods that address a resource take its ID or the
//! resource itself. Every call returns [`Error`] on failure; requests are
//! retried on HTTP 429, 5xx and transient network failures, and calls that
//! create a resource only when the request was not sent.
#![warn(missing_docs)]

mod auth;
mod client;
mod error;
mod retry;
mod types;

pub use auth::is_free_account_auth_key;
/// The `chrono` version whose date types appear in this crate's API.
pub use chrono;
pub use client::{
    CorrectText, CreateDeveloperKey, CreateExampleDocumentImport, CreateMultilingualGlossary,
    CreateMultilingualGlossaryFromCsv, CreateSpokenTerms, CreateStyleProfile, CreateStyleRule,
    CreateStyleRuleCustomInstruction, CreateTranslationMemoryImport, CustomInstructionInput,
    DeactivateDeveloperKey, DeepLAdminClient, DeepLAdminClientBuilder, DeepLClient,
    DeepLClientBuilder, ExportTranslationMemoryToFilepath, GetAllStyleRules,
    GetCustomTagUsageAnalytics, GetLanguagePairUsageAnalytics, GetLanguagesForResource,
    GetUsageAnalytics, ImportExampleDocumentFromFilepath, ImportTranslationMemoryFromFilepath,
    ListExampleDocuments, ListStyleProfiles, ListTranslationMemories,
    ListTranslationMemorySegments, RenameDeveloperKey, RephraseText,
    ReplaceMultilingualGlossaryDictionary, ReplaceMultilingualGlossaryDictionaryFromCsv,
    ReplaceSpokenTermsList, SetDeveloperKeyUsageLimits, TranslateDocument, TranslateDocumentUpload,
    TranslateDocumentWaitUntilDone, TranslateText, UpdateMultilingualGlossary,
    UpdateMultilingualGlossaryDictionary, UpdateMultilingualGlossaryDictionaryFromCsv,
    UpdateMultilingualGlossaryName, UpdateSpokenTerms, UpdateStyleProfile,
    UpdateStyleRuleConfiguredRules, UpdateStyleRuleCustomInstruction, UpdateStyleRuleName,
    UploadExampleDocumentFile, UploadTranslationMemoryFile, WaitUntilExampleDocumentJobDone,
    WaitUntilTranslationMemoryJobDone,
};
pub use error::Error;
pub use retry::{Sleeper, TokioSleeper};
pub use types::{
    AdminDate, AdminUsageBreakdown, AdminUsageGroupBy, AdminUsageReport, ConfiguredRules,
    CustomInstruction, CustomInstructionRef, CustomTagUsage, CustomTagUsageAggregateBy,
    CustomTagUsageBreakdown, CustomTagUsageReport, DeveloperKey, DeveloperKeyRef,
    DeveloperKeyUsageLimits, DeveloperKeyUsageLimitsUpdate, DocumentHandle, DocumentStatus,
    DocumentStatusCode, ExampleDocumentImport, ExampleDocumentImportRef, ExampleDocumentInfo,
    ExampleDocumentJob, ExampleDocumentJobRef, ExampleDocumentJobResult, ExampleDocumentJobStatus,
    ExampleDocumentRef, Formality, GlossaryEntries, GlossaryLanguagePair, KeyUsage, Language,
    LanguageFeature, LanguageInclude, LanguagePairUsage, LanguagePairUsageGroupBy,
    LanguagePairUsageReport, LanguageResource, LanguageResourceName, LanguageSupport, ModelType,
    MultilingualGlossaryDictionaryEntries, MultilingualGlossaryDictionaryInfo,
    MultilingualGlossaryInfo, MultilingualGlossaryRef, OnNoMatch, ResourceFeature,
    SentenceSplittingMode, SkippedTranslationMemory, SpokenTerms, SpokenTermsEntries,
    SpokenTermsList, SpokenTermsRef, StyleProfile, StyleProfileRef, StyleRuleInfo, StyleRuleRef,
    TagHandlingMode, TagHandlingVersion, TextRange, TextResult, TextResultCustomizations,
    TranslationCustomizations, TranslationMemoryCustomization, TranslationMemoryExport,
    TranslationMemoryImport, TranslationMemoryImportRef, TranslationMemoryInfo,
    TranslationMemoryJob, TranslationMemoryJobRef, TranslationMemoryJobResult,
    TranslationMemoryJobStatus, TranslationMemoryMatch, TranslationMemoryRef,
    TranslationMemorySegment, TranslationMemorySegments, TranslationMemoryTargetSegment,
    UnknownValue, Usage, UsageDetail, UsageProduct, WriteResult, WritingStyle, WritingTone,
};

/// Convenience result alias used throughout the crate.
pub type Result<T> = std::result::Result<T, Error>;
