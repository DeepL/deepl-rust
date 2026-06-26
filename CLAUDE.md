# Claude Code Project Configuration — deepl-rust

## Overview

Async-first Rust client library for the DeepL API. Early-development library
targeting parity with the official DeepL SDK family.

Scope (in): translate, languages, usage, write/rephrase, document translation,
glossaries v3, style rules, TM list. Out: realtime voice, admin, glossary v2.

## Architecture

```
DeepL (client + builder)         src/client.rs   Free/Pro auto-detection, request builders
   ↓ reqwest (async, rustls)
Error taxonomy                   src/error.rs    403/429/456 → typed variants
Typed DTOs (serde)               src/types.rs    TextResult, Formality, …
```

The official [OpenAPI spec](https://github.com/DeepLcom/openapi) is the
authoritative contract — model DTOs against it; do not full-codegen the client.

## Development philosophy

### TDD (strict)

1. **Red** — failing test that defines the behavior.
2. **Green** — minimal code to pass.
3. **Refactor** — improve while green.
4. **Commit** — Conventional Commits, one logical change.

Test behavior, not implementation. Keep tests isolated.

### Tests

- **Unit** — pure logic (e.g. key detection) in `#[cfg(test)]` modules.
- **Integration** — `wiremock` HTTP mocks in `tests/`; the hermetic CI gate.
- **Live** — env-gated on `DEEPL_API_KEY`; skips cleanly when unset. Runs in a
  separate CI job from the hermetic unit/mock lane.

## Versioning & changelog

- [Semantic Versioning](https://semver.org/); `0.x` pre-stability.
- Conventional Commits drive the bump: `feat:` → MINOR, `fix:` → PATCH,
  `BREAKING CHANGE:` → MAJOR.
- Every user-facing change → a `[Unreleased]` entry in `CHANGELOG.md` using only
  Added/Changed/Deprecated/Removed/Fixed/Security.

## Code style

- Comment sparingly — only where behavior is non-obvious.
- Type everything; avoid `unwrap()` in library code (return `Result`).
- `cargo fmt` + `cargo clippy -D warnings` are clean before commit.
- Public items carry rustdoc; MSRV is 1.75.

## Commands

```bash
cargo build
cargo test
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
```

## Pre-commit checklist

- [ ] `cargo test` passes
- [ ] `cargo fmt --check` + `cargo clippy -D warnings` clean
- [ ] Unit + integration tests for new behavior (TDD)
- [ ] `CHANGELOG.md` updated under `[Unreleased]`
- [ ] `README.md` roadmap/usage updated if user-facing
- [ ] rustdoc on new public items
- [ ] Commit messages follow Conventional Commits
