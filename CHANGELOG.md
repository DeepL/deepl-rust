# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Changed

- **Breaking:** style rule methods follow the names of the other DeepL SDKs:
  `list_style_rules` is now `get_all_style_rules`, `rename_style_rule` is
  `update_style_rule_name`, `replace_configured_rules` is
  `update_style_rule_configured_rules`, `add_custom_instruction` is
  `create_style_rule_custom_instruction`, `get_custom_instruction` is
  `get_style_rule_custom_instruction`, `replace_custom_instruction` is
  `update_style_rule_custom_instruction` and `delete_custom_instruction` is
  `delete_style_rule_custom_instruction`. They take the style rule as its ID
  or a `StyleRuleInfo`, and the custom instruction as its ID or a
  `CustomInstruction`. `get_all_style_rules`, the update methods and
  `create_style_rule_custom_instruction` return request builders.
- **Breaking:** `StyleRule` is now `StyleRuleInfo`; its `creation_time` and
  `updated_time` are `chrono::DateTime<Utc>`, and `configured_rules` is a
  `ConfiguredRules` map (category → rule → option) instead of a JSON value.
  `NewCustomInstruction` is now `CustomInstructionInput`, built with
  `CustomInstructionInput::new(label, prompt)`.
- **Breaking:** `create_style_rule_custom_instruction` takes the label,
  prompt and an optional `source_language(..)`, and returns the created
  `CustomInstruction` instead of the style rule list;
  `update_style_rule_custom_instruction` takes the same arguments.
- **Breaking:** the style rule methods return `Error::Argument` without
  sending a request for an empty style rule ID, instruction ID, name,
  language, label or prompt, and for an empty `source_language`.
- `update_style_rule_configured_rules` sends the rules map as the request
  body, as the API expects, instead of wrapping it in a `configured_rules`
  field.

- **Breaking:** `rephrase_text` takes one text and its `send()` returns one
  `WriteResult`; the new `rephrase_texts` takes a list and returns
  `Vec<WriteResult>`. `RephraseText` has a type parameter for the result.
- **Breaking:** `RephraseText::writing_style` and `RephraseText::tone` no
  longer clear each other; both are sent as set.
- **Breaking:** `WriteResult::detected_source_lang` is now
  `detected_source_language`.
- **Breaking:** `RephraseText::send` returns `Error::Argument` without sending
  a request for an empty text or `target_lang`, and `Error::Api` when the
  response has fewer results than texts sent.

- **Breaking:** `Usage` follows the API's usage response: new
  `api_key_character`, `speech_to_text_minutes`, `speech_to_speech_minutes`,
  `products` (`UsageProduct`), `start_time` and `end_time`.
  `any_limit_reached()` is now `any_character_limit_reached()` and considers
  `character` and `api_key_character` only. `Usage`, `UsageDetail` and
  `UsageProduct` are `#[non_exhaustive]`.
- **Breaking:** `DeepL` is now `DeepLClient` and `DeepLBuilder` is
  `DeepLClientBuilder`. `DeepLClient::new` returns `Result`.
- **Breaking:** `Error` is reworked: `Authorization` (401 and 403), `NotFound`
  (404), `TooManyRequests`, `QuotaExceeded`, `Api`, `Connection`, `Argument`,
  `Io` and `DocumentTranslation`. Every error from an API response keeps the
  API's error message; new `Error::status()` and `Error::should_retry()`. A
  response that does not parse is `Error::Api`, not a network error.
- **Breaking:** retries follow a new schedule: `max_retries` (default 5)
  retries after the first attempt; the first wait is 1 s, then 1.6 times the
  previous, at most 120 s, with ±23 % jitter. TLS errors and proxy error
  answers are not retried. Calls that create a resource retry only when the
  request was not sent; `upload_document` now retries on 429.
- **Breaking:** requests time out after 10 s per attempt by default.
- **Breaking:** the auth key is trimmed; an empty key, an invalid
  `server_url` or an invalid proxy is `Error::Argument` at construction.
- **Breaking:** the `User-Agent` is `deepl-rust/<version> (<os> <arch>)
  rustc/<version>`, plus `<app>/<version>` with `app_info`.
- **Breaking:** `Formality`, `ModelType`, `SentenceSplittingMode`,
  `TagHandlingMode`, `TagHandlingVersion`, `WritingStyle`, `WritingTone`,
  `DocumentStatusCode` and `EntriesFormat` are open enums: `#[non_exhaustive]`,
  no longer `Copy`, with an `Other(String)` variant. A value the crate does not
  know in a response (`TextResult::model_type_used`,
  `TextResult::tag_handling_version`, `DocumentStatus::status`, …) is kept in
  `Other` instead of failing the call, and the document polling loop keeps
  polling on an unknown status. The option setters (`formality`, `model_type`,
  `split_sentences`, `tag_handling`, `tag_handling_version`, `writing_style`,
  `tone`) take `impl Into<Enum>`, so they also accept any string, which is sent
  as given. Each enum has `as_str()` and `From<&str>`/`From<String>`.
- **Breaking:** `SplitSentences` is now `SentenceSplittingMode`, `TagHandling`
  is `TagHandlingMode`, `Tone` is `WritingTone` and `DocStatus` is
  `DocumentStatusCode`.
- **Breaking:** `translate_text` takes one text and its `send()` returns one
  `TextResult`; the new `translate_texts` takes a list and returns
  `Vec<TextResult>`. `TranslateText` has a type parameter for the result.
- **Breaking:** text translation always sends `show_billed_characters`, and
  `TextResult::billed_characters` is a `u64` instead of an `Option<u64>`.
- **Breaking:** the text translation options `glossary_id`, `style_id` and
  `translation_memory_id` are now `glossary`, `style_rule` and
  `translation_memory`. They and `glossary_ids` take an ID or the resource
  (`&Glossary`, `&StyleRule`, `&TranslationMemory`).
- **Breaking:** `TranslateText::send` returns `Error::Argument` without
  sending a request for an empty text, `target_lang` or `source_lang`, for
  `glossary` together with `glossary_ids` or more than five `glossary_ids`,
  and for a `translation_memory_threshold` without `translation_memory` or
  above 100.
- **Breaking:** document translation follows the method names of the other
  DeepL SDKs: `translate_document` (upload, wait, download),
  `translate_document_upload`, `translate_document_get_status`,
  `translate_document_wait_until_done` and `translate_document_download`. The
  first, second and fourth return request builders.
- **Breaking:** waiting for a document checks its status every 5 s and has no
  time limit unless `timeout(..)` is set (was: 5–30 s following
  `seconds_remaining`, at most 5 minutes). A failed translation or an expired
  timeout is `Error::Api`.
- **Breaking:** `Error::DocumentTranslation` wraps every failure of
  `translate_document`, with the `DocumentHandle` once the document was
  uploaded. A missing input file is `Error::Argument`; an existing output file
  is an error before any request, and the output is removed on failure and
  when the future is dropped (also for `translate_document_download`).
- **Breaking:** `DocumentStatus` has `document_id`; `seconds_remaining` is an
  `Option<u32>`.
- **Breaking:** multilingual glossary methods follow the names of the other
  DeepL SDKs: `create_glossary` is now `create_multilingual_glossary`,
  `list_glossaries` is `list_multilingual_glossaries`, `get_glossary` is
  `get_multilingual_glossary`, `rename_glossary` is
  `update_multilingual_glossary_name`, `get_glossary_entries` is
  `get_multilingual_glossary_dictionary_entries`,
  `replace_glossary_dictionary` is `replace_multilingual_glossary_dictionary`,
  `delete_glossary_dictionary` is `delete_multilingual_glossary_dictionary`
  and `delete_glossary` is `delete_multilingual_glossary`. They take the
  glossary as its ID or a `MultilingualGlossaryInfo`. The create, rename and
  replace methods return request builders.
- **Breaking:** `Glossary` is now `MultilingualGlossaryInfo`,
  `GlossaryDictionaryInfo` is `MultilingualGlossaryDictionaryInfo` and
  `GlossaryDictionary` is `MultilingualGlossaryDictionaryEntries`, whose
  `entries` are `GlossaryEntries` instead of a TSV or CSV string.
  `MultilingualGlossaryInfo::creation_time` is a `chrono::DateTime<Utc>` and
  `MultilingualGlossaryDictionaryInfo::entry_count` a `u32`.
- **Breaking:** the glossary methods return `Error::Argument` without sending
  a request for an empty glossary ID, name, language code or CSV content, no
  dictionaries, a dictionary without entries, and a term that is empty after
  trimming or contains a control character. Terms are sent trimmed.
- **Breaking:** `get_multilingual_glossary_dictionary_entries` returns
  `Error::NotFound` when the response holds no dictionary.
- The per-attempt timeout no longer cuts a document transfer that still
  moves: a download restarts it with each chunk received, and an upload gets
  time for its send buffers to drain at 16 KiB/s after the last chunk the
  connection takes.
- Glossary, style rule, custom instruction and document ids are
  percent-encoded in URL paths (a space is `%20`).
- A document download cut off mid-body is retried from the start.
- **Breaking:** `get_source_languages` and `get_target_languages` read
  `GET /v3/languages?resource=translate_text`. Codes stay in upper case.
  `Language::supports_formality` is an `Option<bool>`: `None` on source
  languages instead of `false`.
- **Breaking:** `get_glossary_language_pairs` is now `get_glossary_languages`
  and reads `GET /v3/languages?resource=glossary`. Language codes are in upper
  case.
- Query values are percent-encoded with a space as `%20`.

- **Breaking:** `TranslationMemory` is now `TranslationMemoryInfo`, with
  `creation_time` and `updated_time`; `segment_count` is a `u32`.
- **Breaking:** `list_translation_memories` returns a request builder with
  `page(..)` and `page_size(..)`; finish it with `.send().await`.

### Removed

- **Breaking:** `Usage::document` and `Usage::team_document`; the API returns
  these counts for no current account.
- **Breaking:** `upload_document`, `DocumentUpload`, `document_status`,
  `download_document` and `translate_document_from_path`; see the new
  document methods.
- **Breaking:** `EntriesFormat`; dictionaries are sent as TSV, and the
  `*_from_csv` methods send CSV.
- **Breaking:** `DeepLBuilder::user_agent`; set a `User-Agent` with `headers`.
- **Breaking:** `TranslateText::show_billed_characters`; billed characters are
  always requested.
- `Retry-After` headers are no longer honoured.
- The shared contract fixtures (`fixtures/`); their cases are in the offline
  tests.
- The real-API tests read `DEEPL_AUTH_KEY` instead of `DEEPL_API_KEY`.

### Added

- `DeepLAdminClient` for the Admin API, built with `DeepLAdminClient::new` or
  `DeepLAdminClient::builder` (the client options of `DeepLClient`; the
  default server is always `https://api.deepl.com`). Developer keys:
  `create_developer_key`, `list_developer_keys`, `deactivate_developer_key`,
  `rename_developer_key` and `set_developer_key_usage_limits`, with the
  `DeveloperKey` model, `DeveloperKeyRef` and `DeveloperKeyUsageLimitsUpdate`.
  Usage analytics: `get_usage_analytics`, `get_custom_tag_usage_analytics` and
  `get_language_pair_usage_analytics`, with the `AdminUsageReport`,
  `CustomTagUsageReport` and `LanguagePairUsageReport` models. Report dates
  take a `chrono::NaiveDate`, a `chrono::DateTime` (sent as its UTC date) or a
  `YYYY-MM-DD` string (`AdminDate`). `create_developer_key` is retried only
  when the request was not sent.

- Translation memory files: `upload_translation_memory_file` (to the
  pre-signed upload URL, as a `TranslationMemoryImport` or the URL, via the
  new `TranslationMemoryImportRef`), `download_translation_memory_export`,
  `wait_until_translation_memory_job_done` (every 5 s, with `timeout(..)`),
  and the file helpers `import_translation_memory_from_filepath` and
  `export_translation_memory_to_filepath`. The upload and download send no
  `Authorization` header and none of the client's headers, only the
  `User-Agent`; an error answer from them is `Error::Api` with its status.
  Failures of the file helpers are the new `Error::TranslationMemoryJob`,
  which keeps the job ID and the last job status.

- Translation memories: `get_translation_memory`,
  `delete_translation_memory`, `list_translation_memory_segments` (cursor
  pages, text filter), `create_translation_memory_import`,
  `create_translation_memory_export` and `get_translation_memory_job`, with
  the `TranslationMemorySegments`, `TranslationMemorySegment`,
  `TranslationMemoryTargetSegment`, `TranslationMemoryImport`,
  `TranslationMemoryExport`, `TranslationMemoryJob` and
  `TranslationMemoryJobResult` models, the open `TranslationMemoryJobStatus`
  enum and `TranslationMemoryJobRef`. The import and export requests are
  retried only when they were not sent.

- Spoken terms: `create_spoken_terms`, `list_spoken_terms`,
  `get_spoken_terms`, `update_spoken_terms`, `delete_spoken_terms`,
  `get_spoken_terms_entries`, `replace_spoken_terms_list` and
  `delete_spoken_terms_list`, with the `SpokenTerms`, `SpokenTermsList` and
  `SpokenTermsEntries` models and `SpokenTermsRef`. Terms are trimmed and
  checked before sending; `create_spoken_terms` is retried only when the
  request was not sent.

- Style profiles: `list_style_profiles`, `create_style_profile`,
  `get_style_profile`, `update_style_profile` and `delete_style_profile`, with
  the `StyleProfile` model. `create_style_profile` is retried only when the
  request was not sent.
- `StyleProfileRef` accepts a `StyleProfile`, so `style_profile(..)` on
  `translate_text` and `translate_document` takes the object as well as its ID.

- `get_all_style_rules` takes `page(..)` and `page_size(..)` as well as
  `detailed(..)`.
- `extra_body_parameters` on `update_style_rule_name`,
  `update_style_rule_configured_rules`,
  `create_style_rule_custom_instruction` and
  `update_style_rule_custom_instruction`.
- `correct_text` and `correct_texts` (`POST /v2/write/correct`): correct the
  grammar, spelling and punctuation of one text or a list, optionally into a
  `target_lang`. They return `WriteResult`s and take `extra_body_parameters`.
- `update_multilingual_glossary` with `name` and `dictionaries`, which
  changes the name and merges entries into dictionaries in one request.
- `update_multilingual_glossary_dictionary`, to merge entries into one
  dictionary.
- `create_multilingual_glossary_from_csv`,
  `update_multilingual_glossary_dictionary_from_csv` and
  `replace_multilingual_glossary_dictionary_from_csv`, which take the entries
  as CSV.
- `GlossaryEntries`, with `from_tsv` and `to_tsv`.
- `extra_body_parameters` on every glossary create, update and replace
  builder.
- `translate_texts`, to translate a list of texts in one request.
- `TranslateText::style_profile`, to translate with a style profile.
- `MultilingualGlossaryRef`, `StyleRuleRef`, `StyleProfileRef` and
  `TranslationMemoryRef`: what options that address a resource accept, built
  from an ID (`&str` or `String`) or the resource.
- `DeepLClientBuilder::headers`, `max_retries` and `app_info`.
- `extra_body_parameters` on `TranslateText`, `RephraseText` and
  `CreateStyleRule`.
- Document upload options `source_lang`, `glossary`, `glossary_ids`,
  `style_rule`, `style_profile`, `translation_memory`,
  `translation_memory_threshold`, `filename`, `output_format`,
  `enable_watermark` and `extra_body_parameters`; the upload returns
  `Error::Argument` without sending a request for the same invalid
  combinations as text translation, and for a glossary without `source_lang`.
- `translate_document_wait_until_done` with `timeout(..)`.
- `DocumentStatus::ok()` and `DocumentStatus::done()`.
- `Error::DocumentNotReady`: HTTP 503 on a document download, after retries.
- `is_free_account_auth_key`.
- `get_language_resources`, returning `LanguageResource` with
  `ResourceFeature`s.
- `get_languages_for_resource` with the `include` option, returning
  `LanguageSupport` with `LanguageFeature`s; `LanguageResourceName` and
  `LanguageInclude` are open enums.
- Async-first `DeepL` client with builder, Free/Pro endpoint auto-detection
  from the `:fx` key suffix, and `translate_text`.
- Read endpoints: `get_source_languages` / `get_target_languages` (typed
  `Language` with a `supports_formality` flag), `get_usage` (grouped `Usage`
  subtypes with a derived `limit_reached`), and `get_glossary_language_pairs`.
- Full `translate_text` options via chainable setters: `context`, `model_type`
  (`ModelType`), `split_sentences` (`SentenceSplittingMode`), `preserve_formatting`,
  `outline_detection`, `glossary_id`, `style_id`, `tag_handling` (`TagHandlingMode`)
  with `splitting_tags`/`non_splitting_tags`/`ignore_tags`, and
  `show_billed_characters`. `TextResult` now also exposes `billed_characters`,
  `model_type_used`, and `tag_handling_version`.
- Contract test fixtures (`fixtures/index.json`) derived from the official
  OpenAPI spec, shared with the Haskell SDK; contract tests pin the exact
  request serialization and response decoding for every option and read
  endpoint.
- Remaining documented translate options: `glossary_ids` (up to five),
  `tag_handling_version` (typed `TagHandlingVersion`, also now the type of
  `TextResult::tag_handling_version`), `translation_memory_id` /
  `translation_memory_threshold`, and `custom_instructions`.
- Document translation: `upload_document` (multipart, never auto-retried),
  `document_status`, `download_document` (streamed via `Response::chunk` to a
  file, bounded memory), and the `translate_document_from_path` convenience.
  New `Error::Document` carries the `DocumentHandle` for recovery without
  re-upload; new `Error::Io` for local file failures.
- Multilingual (v3) glossary management: `create_glossary`, `list_glossaries`,
  `get_glossary`, `delete_glossary`, `rename_glossary`, `get_glossary_entries`,
  `replace_glossary_dictionary`, and `delete_glossary_dictionary`. New typed
  `Glossary`, `GlossaryDictionary`, `GlossaryDictionaryInfo`, and
  `EntriesFormat` (`Tsv`/`Csv`) DTOs.
- Text improvement: `rephrase_text` returns a `RephraseText` builder
  (`target_lang`, `writing_style`, `tone`; the latter two mutually exclusive),
  resolving to typed `WriteResult`s. New `WritingStyle` and `WritingTone` enums.
- Style rule lists (v3): `create_style_rule` (a `CreateStyleRule` request
  builder — chain `.configured_rules(..)` / `.custom_instructions(..)` then
  `.send()`, so new optional params stay SemVer-compatible), `list_style_rules`
  (with `detailed`), `get_style_rule`, `rename_style_rule`, `delete_style_rule`,
  `replace_configured_rules`, and custom-instruction CRUD
  (`add_custom_instruction`, `get_custom_instruction`,
  `replace_custom_instruction`, `delete_custom_instruction`). New `StyleRule`,
  `CustomInstruction`, and `NewCustomInstruction` types; `configured_rules` is
  kept as an opaque `serde_json::Value`.
- `list_translation_memories` with a typed `TranslationMemory`.
- Client configuration on `DeepLBuilder`: `timeout`, `proxy`, `user_agent`,
  `send_platform_info`, and `danger_accept_invalid_certs`. The default
  `User-Agent` is `deepl-rust/<version> (<os>; <arch>)`, sent on every request;
  `send_platform_info(false)` drops the platform suffix. New `Error::Config`
  for invalid configuration (e.g. a malformed proxy URL).
- `Error` taxonomy (`Auth`/`TooManyRequests`/`Quota`/`Api`/`Network`) mapping
  DeepL status codes 403/429/456.
- Injectable `Sleeper` (default `TokioSleeper`) and automatic retry on
  429/5xx/network with full-jitter exponential backoff, honoring `Retry-After`
  (delay-seconds or HTTP-date); 403/456 are terminal.
- Test suite: unit coverage for key detection, `wiremock` integration tests
  (round-trip + auth failure), retry tests (Retry-After honored, give-up after
  max attempts, terminal 403, full-jitter bounds), and an env-gated live test.

### Changed

- `translate_text` now returns a `TranslateText` request builder: call
  `.send().await`, chaining optional `.formality(..)` / `.source_lang(..)`.
  Adding future options is a SemVer-compatible change.
- `DeepLBuilder::build` now returns `Result<DeepL, Error>` (configuration such
  as a proxy URL can fail). `DeepL::new` is unchanged and infallible.
- Document polling now times out on a 5-minute total wait budget (measured from
  the injected sleeps) with a 5 s–30 s inter-poll interval, replacing the prior
  fixed 60-poll cap.

### Security

- Auth key wrapped in a redacting type — never appears in `Debug`/`Display` or
  error output, even if an enclosing type derives `Debug`.
- `DocumentHandle`'s `Debug` redacts `document_key` (a bearer credential that
  authorizes download); the field is retained for recovery but never printed,
  including via `Error::Document`'s derived `Debug`. `document_id` stays visible.
