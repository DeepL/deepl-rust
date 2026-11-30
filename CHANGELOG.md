# Changelog
All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]
### Added
- `DocumentHandle::new(document_id, document_key)` to resume a document
  translation from a stored ID and key.
- `Language::new(code, name)` and `GlossaryLanguagePair::new(source_lang,
  target_lang)`, to build these values in tests.
- `Error::Connection` has a `source` field with the HTTP client error (without
  the request URL) and returns it from `std::error::Error::source()`.
- `chrono` is re-exported as `deepl::chrono`.
- Every result struct implements `PartialEq`, so results can be compared in
  tests with `assert_eq!`.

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
- **Breaking:** every variant of `Error` is a `#[non_exhaustive]` struct
  variant; match them with `..`. `Error::Argument(message)` is now
  `Error::Argument { message, .. }` and `Error::Io(error)` is
  `Error::Io { source, .. }`.
- **Breaking:** an error with a cause returns it from
  `std::error::Error::source()` and no longer repeats it in its own message,
  so error reporters that print the source chain (`anyhow`, `eyre`) show it
  once. `Error::DocumentTranslation` prints `document translation failed`,
  `Error::TranslationMemoryJob` `translation memory job failed`, `Error::Io`
  `I/O error`, and `Error::Connection` `connection failure` (its `message`
  is the top-level failure only). Print the chain to see the cause.
- **Breaking:** the request builders (`TranslateText`, `TranslateDocument`, ...)
  own a clone of the client and have no lifetime parameter, so
  `client.translate_text(..).send()` can be passed to `tokio::spawn`. Remove
  the `'_` from builder types you name: `TranslateText<'_, TextResult>` is now
  `TranslateText<TextResult>`.
- **Breaking:** the open enums' variant for a value this crate does not know is
  `Unknown(UnknownValue)` instead of `Other(String)`. It cannot be built or
  matched by its text, so adding a variant in a minor release cannot change
  which match arm runs. Build one with `From<&str>`, read it with `as_str()`.
- **Breaking:** the response structs no longer implement `Eq`, and
  `UsageDetail` no longer implements `Copy`, so fields of any type can be added
  later. `PartialEq` and `Clone` stay. Borrow a `UsageDetail` out of `Usage`
  (`if let Some(character) = &usage.character`) or clone it.
- **Breaking:** `StyleRuleInfo::version` is a `u32` (was `u64`).
- **Breaking:** the TLS features are `rustls` (default) and `native-tls`;
  `rustls-tls` is renamed to `rustls`. `rustls` now verifies certificates
  against the operating system's trust store instead of bundled Mozilla roots,
  and building it needs a C compiler. The TLS backend is only built when its
  feature is on: `default-features = false, features = ["native-tls"]` no
  longer also builds `rustls`, and with no TLS feature `https` requests fail.
- The HTTP client is `reqwest` 0.13 (was 0.12).

### Removed
- **Breaking:** `impl From<std::io::Error> for Error`. The `?` operator no
  longer turns an `std::io::Error` of your own code into a `deepl::Error`. A
  function that does its own I/O next to DeepL calls needs an error type that
  holds both, for example `Box<dyn std::error::Error>` or `anyhow::Error`.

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
