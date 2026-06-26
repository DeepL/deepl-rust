# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- Async-first `DeepL` client with builder, Free/Pro endpoint auto-detection
  from the `:fx` key suffix, and `translate_text`.
- Read endpoints: `get_source_languages` / `get_target_languages` (typed
  `Language` with a `supports_formality` flag), `get_usage` (grouped `Usage`
  subtypes with a derived `limit_reached`), and `get_glossary_language_pairs`.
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

### Security

- Auth key wrapped in a redacting type — never appears in `Debug`/`Display` or
  error output, even if an enclosing type derives `Debug`.
