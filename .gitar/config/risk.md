## Jira projects

- AX

## 1. Risk assessment

### High risk

An MR is **High** risk when it does any of the following:

- Breaks the public API of the `deepl` crate (the items `src/lib.rs` re-exports from `src/client.rs`,
  `src/client/admin.rs`, `src/types.rs`, `src/error.rs`, `src/retry.rs` and `src/auth.rs`): removes or
  renames a public type, function, method, builder option, field, variant or constant; changes a
  signature, field type or default value; adds `#[non_exhaustive]` to a public item, a variant to an
  exhaustive enum or a required method to the `Sleeper` trait; removes a derived trait; or changes
  the behavior of an existing public function.
- Removes, renames or changes the default of a Cargo feature (`default`, `rustls`, `native-tls` in
  `Cargo.toml`).
- Raises the minimum supported Rust version or the edition: `rust-version` and `edition` in
  `Cargo.toml`, the `.msrv_base` image in `.gitlab-ci.yml`, the `msrv` toolchain in
  `.github/workflows/ci.yml`.
- Changes how requests are built or sent: the server URL selection (`FREE_API_URL`, `PRO_API_URL`,
  `server_url`), the Free key detection (`is_free_account_auth_key`), the `Authorization` header, the
  `User-Agent` (`user_agent` in `src/client.rs`, `build.rs`), retries, backoff and timeouts
  (`src/retry.rs`), proxy or TLS setup in `DeepLClientBuilder::build` or
  `DeepLAdminClientBuilder::build`, or the JSON field names of the request and response types in
  `src/types.rs`.
- Changes how `src/client/admin.rs` creates, deactivates or limits developer keys, or what
  `tests/live.rs` does with the real admin key.
- Changes the package or its publication: `name`, `[lib] name`, `include` or `license` in
  `Cargo.toml`, `.releaserc.mjs`, `.github/workflows/release.yml` or the `publish to crates.io` job.
- Adds an internal reference (internal hostname or URL, chat channel or person's
  name) to a tracked file. Every tracked file is mirrored to the public GitHub repository.
- Adds, removes or updates a dependency in `[dependencies]` or `[build-dependencies]` of
  `Cargo.toml`, including its version or features. It changes what users of the published crate
  install.
- Changes `.auto-approve.yaml` or a Renovate config (`renovate.json`, `renovate.json5`,
  `.renovaterc`, `.renovaterc.json`). They decide which merge requests bots approve or merge
  without a review.
- Cuts a release: it updates the version in `Cargo.toml` or `current_version` in
  `.bumpversion.toml`, or moves the `## [Unreleased]` section of `CHANGELOG.md` into a version
  section.

### Medium risk

An MR is **Medium** risk when it does any of the following and nothing in the High list:

- Changes other logic in `src/**`, including error messages and error mapping in `src/error.rs`.
- Adds or changes a dev-dependency in `[dev-dependencies]` of `Cargo.toml`.
- Removes a test or loosens an assertion in `tests/**` or in a `#[cfg(test)]` module.
- Changes a released section (any `## [x.y.z]`) of `CHANGELOG.md`.
- Changes more than 300 lines in `src/**`.
- Removes, skips or weakens a check: a CI job or script line, an added `allow_failure`,
  `-D warnings`, `[lints]` in `Cargo.toml`, `#![warn(missing_docs)]`, or the patterns of `ci/clean-repo-lint.sh`.

## 2. Auto-approval criteria

None beyond the central policy.

## 3. Auto-apply criteria

Gitar must **not** apply changes on its own when:

- The change touches a public item in `src/**`, or alters behavior: logic, defaults, error handling,
  retries or request building.
- The change touches `Cargo.toml`, `.bumpversion.toml`, `.releaserc.mjs` or a released section of
  `CHANGELOG.md`.
