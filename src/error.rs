use thiserror::Error;

use crate::types::DocumentHandle;

/// Max bytes of an API error body retained in [`Error::Api`] — bounds leakage
/// of user text / handles into error values.
const MAX_ERROR_BODY: usize = 200;

/// Errors surfaced by the DeepL client.
///
/// Covers the auth/rate-limit/quota status codes (403/429/456), any other
/// non-success response ([`Error::Api`]), transport failures
/// ([`Error::Network`]), a failed/timed-out document translation carrying its
/// handle for recovery ([`Error::Document`]), local I/O ([`Error::Io`]), and
/// invalid client configuration ([`Error::Config`]).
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

    /// A document translation failed (or timed out) server-side. Carries the
    /// [`DocumentHandle`] so the caller can re-poll or re-download without
    /// re-uploading (which would re-bill).
    #[error("document translation failed: {message}")]
    Document {
        /// The handle for the failed translation, for recovery.
        handle: DocumentHandle,
        /// The server-provided reason, when available.
        message: String,
    },

    /// A local I/O failure reading the input or writing the downloaded result.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    /// Invalid client configuration (e.g. a malformed proxy URL, or the HTTP
    /// client could not be built).
    #[error("client configuration error: {0}")]
    Config(String),
}

impl Error {
    /// Wrap a transport error, stripping the URL so it cannot leak.
    pub(crate) fn network(e: reqwest::Error) -> Self {
        Error::Network(e.without_url())
    }

    /// Wrap a client-construction error (proxy URL / TLS / builder), stripping
    /// the URL so it cannot leak.
    pub(crate) fn config(e: reqwest::Error) -> Self {
        Error::Config(e.without_url().to_string())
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
