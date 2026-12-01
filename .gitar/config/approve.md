# Auto-approval policy for deepl-rust

This repository adopts the global policy. It removes no allowed class and adds the deny rules below.

As a review-by-risk pilot repository (`P-1`), it is rated against `.gitar/config/risk.md`.

## Deny rules

Leave the merge request for human review when it:

- adds, removes or updates a dependency in `[dependencies]` or `[build-dependencies]` of
  `Cargo.toml`, including its version or features, because these updates change what users of the
  published crate install;
- adds or changes `.auto-approve.yaml` or a Renovate config (`renovate.json`, `renovate.json5`,
  `.renovaterc`, `.renovaterc.json`);
- cuts a release: it updates the version in `Cargo.toml` or `current_version` in
  `.bumpversion.toml`, or moves the `## [Unreleased]` section of `CHANGELOG.md` into a version
  section.
