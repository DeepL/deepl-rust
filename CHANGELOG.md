# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- Async-first `DeepL` client with builder, Free/Pro endpoint auto-detection
  from the `:fx` key suffix, and `translate_text`.
- `Error` taxonomy (`Auth`/`TooManyRequests`/`Quota`/`Api`/`Network`) mapping
  DeepL status codes 403/429/456.
- Test suite: unit coverage for key detection, `wiremock` integration tests
  (round-trip + auth failure), and an env-gated live integration test.
