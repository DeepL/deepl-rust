use thiserror::Error;

/// Max bytes of an API error body retained in [`Error::Api`] — bounds leakage
/// of user text / handles into error values.
const MAX_ERROR_BODY: usize = 200;

/// Errors surfaced by the DeepL client.
///
/// Covers the transport plus the auth/quota/rate-limit cases reachable from
/// `translate_text`. Validation and document-handle variants are planned.
#[derive(Debug, Error)]
pub enum Error {
    /// 403 — the auth key was rejected.
    #[error("authentication failed (check your DeepL auth key)")]
    Auth,

    /// 429 — too many requests; the client backs off and retries.
    #[error("too many requests; retry after backoff")]
    TooManyRequests,

    /// 456 — the account's character quota is exhausted.
    #[error("quota exceeded for the current billing period")]
    Quota,

    /// Any other non-success HTTP status. The body is truncated.
    #[error("DeepL API returned status {status}: {body}")]
    Api {
        /// The HTTP status code returned by the API.
        status: u16,
        /// The response body, truncated to bound leakage.
        body: String,
    },

    /// Transport-level failure. The URL is stripped (it may carry document
    /// handles), so neither `Display` nor the source echoes it.
    #[error("network error: {0}")]
    Network(#[source] reqwest::Error),
}

impl Error {
    /// Wrap a transport error, stripping the URL so it cannot leak.
    pub(crate) fn network(e: reqwest::Error) -> Self {
        Error::Network(e.without_url())
    }
}

/// Map a non-success HTTP status to a typed [`Error`], truncating the body.
pub(crate) fn map_status(status: u16, body: String) -> Error {
    match status {
        403 => Error::Auth,
        429 => Error::TooManyRequests,
        456 => Error::Quota,
        _ => Error::Api {
            status,
            body: body.chars().take(MAX_ERROR_BODY).collect(),
        },
    }
}
