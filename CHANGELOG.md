# Changelog
All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]
### Added
- `DocumentHandle::new(document_id, document_key)` to resume a document
  translation from a stored ID and key.
- `rustls-tls-native-roots` feature: `rustls` with the operating system's root
  certificates.
- `Error::Connection` has a `cause` field with the HTTP client error (without
  the request URL).
- `Language::new(code, name)` and `GlossaryLanguagePair::new(source_lang,
  target_lang)`, to build these values in tests.

### Changed
- **Breaking:** the response and input structs that were not yet
  `#[non_exhaustive]` now are: `TextResult`, `WriteResult`, `Language`,
  `GlossaryLanguagePair`, `LanguageResource`, `ResourceFeature`,
  `LanguageSupport`, `LanguageFeature`, `MultilingualGlossaryInfo`,
  `MultilingualGlossaryDictionaryInfo`, `MultilingualGlossaryDictionaryEntries`,
  `StyleRuleInfo`, `CustomInstruction`, `CustomInstructionInput`,
  `SpokenTermsEntries`, `DocumentHandle`, `DocumentStatus` and
  `DeveloperKeyUsageLimitsUpdate`. New API fields can then be added in minor
  releases. Build the input structs with their `new` constructors.
- **Breaking:** the struct variants of `Error` are `#[non_exhaustive]`; match
  them with `..`.
- **Breaking:** the `source` field of `Error::DocumentTranslation` and
  `Error::TranslationMemoryJob` is renamed to `cause`, and
  `std::error::Error::source()` returns `None` for them. Their message already
  includes the cause, so error reporters that print the source chain (`anyhow`,
  `eyre`) no longer show it twice.
- **Breaking:** the `reqwest` dependency no longer enables `rustls-tls` by
  itself, so `default-features = false, features = ["native-tls"]` no longer
  also builds `rustls`. With default features off, enable one TLS feature.

### Fixed
- `translate_document_get_status`, `translate_document_wait_until_done` and
  `translate_document_download` return `Error::Argument` for a handle with an
  empty `document_id`, without sending a request.
- A failure to set up the HTTP client (for example no usable root
  certificates) reports its cause in the `Error::Argument` message.

## [1.0.0] - 2026-11-30
### Added
- First release of the DeepL Rust client library: crate `deepl-rust`, imported
  as `deepl`. Minimum supported Rust version 1.86. The README lists every
  method and option.
- `DeepLClient` (`new`, `builder`) and `DeepLAdminClient` (`new`, `builder`),
  with options for `server_url`, `headers`, `max_retries`, `timeout`, `proxy`,
  `send_platform_info` and `app_info`.
- Text translation: `translate_text`, `translate_texts`.
- Document translation: `translate_document`, or step by step with
  `translate_document_upload`, `translate_document_get_status`,
  `translate_document_wait_until_done` and `translate_document_download`.
- Multilingual glossaries: `create_multilingual_glossary`,
  `list_multilingual_glossaries`, `update_multilingual_glossary`.
- Languages and usage: `get_source_languages`, `get_target_languages`,
  `get_usage`. Write: `rephrase_text`, `correct_text`.
- Style rules (`create_style_rule`, `get_all_style_rules`), style profiles
  (`create_style_profile`, `list_style_profiles`), spoken terms
  (`create_spoken_terms`, `list_spoken_terms`) and translation memories
  (`list_translation_memories`, `import_translation_memory_from_filepath`,
  `export_translation_memory_to_filepath`).
- Admin API on `DeepLAdminClient`: developer keys (`create_developer_key`,
  `list_developer_keys`) and usage analytics (`get_usage_analytics`).
- Automatic retries with exponential backoff on HTTP 429, 5xx and transient
  network failures (calls that create a resource retry only when the request
  was not sent), a timeout per attempt, and one `Error` enum for all failures.

[Unreleased]: https://github.com/DeepL/deepl-rust/compare/v1.0.0...HEAD
[1.0.0]: https://github.com/DeepL/deepl-rust/releases/tag/v1.0.0
