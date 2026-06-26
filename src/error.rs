use thiserror::Error;

/// Errors surfaced by the DeepL client.
///
/// Covers the transport plus the auth/quota/rate-limit cases reachable from
/// `translate_text`. Validation and document-handle variants and a full
/// retry/backoff policy are planned.
#[derive(Debug, Error)]
pub enum Error {
    /// 403 — the auth key was rejected.
    #[error("authentication failed (check your DeepL auth key)")]
    Auth,

    /// 429 — too many requests; the client should back off and retry.
    #[error("too many requests; retry after backoff")]
    TooManyRequests,

    /// 456 — the account's character quota is exhausted.
    #[error("quota exceeded for the current billing period")]
    Quota,

    /// Any other non-success HTTP status.
    #[error("DeepL API returned status {status}: {body}")]
    Api {
        /// The HTTP status code returned by the API.
        status: u16,
        /// The raw response body.
        body: String,
    },

    /// Transport-level failure (connection, TLS, timeout, decoding).
    #[error("network error: {0}")]
    Network(#[from] reqwest::Error),
}

/// Map a non-success HTTP status to a typed [`Error`].
pub(crate) fn map_status(status: u16, body: String) -> Error {
    match status {
        403 => Error::Auth,
        429 => Error::TooManyRequests,
        456 => Error::Quota,
        _ => Error::Api { status, body },
    }
}
