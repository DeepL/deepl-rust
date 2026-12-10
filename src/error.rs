use thiserror::Error;

use crate::types::{DocumentHandle, ExampleDocumentJob, TranslationMemoryJob};

/// Max characters of an API error message kept in an [`Error`]: bounds how much
/// response text (user content, document details) ends up in error values.
const MAX_ERROR_MESSAGE: usize = 500;

/// Errors returned by the DeepL client.
///
/// Every variant built from an API response keeps the API's error message.
/// [`Error::status`] returns the HTTP status where there was a response, and
/// [`Error::should_retry`] whether repeating the call could succeed.
///
/// A variant with a cause returns it from [`std::error::Error::source`] and
/// does not repeat it in its own message. To print the whole chain, use an
/// error reporter (`{:#}` with `anyhow`) or walk `source()`.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum Error {
    /// HTTP 401 or 403: the auth key is invalid or not allowed to do this.
    #[error("authorization failed (HTTP {status}): {message}")]
    #[non_exhaustive]
    Authorization {
        /// The HTTP status, 401 or 403.
        status: u16,
        /// The API's error message.
        message: String,
    },

    /// HTTP 404: the resource was not found.
    #[error("not found: {message}")]
    #[non_exhaustive]
    NotFound {
        /// The API's error message.
        message: String,
    },

    /// HTTP 429 after all retries.
    #[error("too many requests: {message}")]
    #[non_exhaustive]
    TooManyRequests {
        /// The API's error message.
        message: String,
    },

    /// HTTP 456: the character or document quota is exceeded.
    #[error("quota exceeded: {message}")]
    #[non_exhaustive]
    QuotaExceeded {
        /// The API's error message.
        message: String,
    },

    /// Any other error from the API: HTTP 400 and every status without its own
    /// variant, a response that does not parse, or a failure the API reports
    /// in a response body (such as a document translation that failed).
    #[error("{}", api_display(status, message))]
    #[non_exhaustive]
    Api {
        /// The HTTP status of the failed response, if the failure had one.
        status: Option<u16>,
        /// The API's error message, or what failed.
        message: String,
        /// Whether a retry could succeed (HTTP 429 or 5xx).
        should_retry: bool,
    },

    /// The request got no HTTP response: DNS, connect, TLS, proxy, timeout or
    /// connection reset.
    #[error("{}", connection_display(message, source))]
    #[non_exhaustive]
    Connection {
        /// What failed, without the causes below it. Never contains the
        /// request URL. With a `source`, this is the source's own message, so
        /// the error prints only `connection failure` and leaves the rest to
        /// the source chain.
        message: String,
        /// Whether a retry could succeed.
        should_retry: bool,
        /// The underlying HTTP client error, without the request URL; `None`
        /// for an attempt timeout. Print it or walk its `source()` chain; its
        /// concrete type can change in a minor release, so downcasting it is
        /// not supported.
        source: Option<Box<dyn std::error::Error + Send + Sync>>,
    },

    /// An argument is invalid; raised before any request is sent.
    #[error("invalid argument: {message}")]
    #[non_exhaustive]
    Argument {
        /// What is wrong with the argument.
        message: String,
    },

    /// A local I/O failure reading an input file or writing an output file.
    #[error("I/O error")]
    #[non_exhaustive]
    Io {
        /// The I/O error.
        source: std::io::Error,
    },

    /// HTTP 503 on a document download, after retries: the translation is not
    /// done yet.
    #[error("document not ready: {message}")]
    #[non_exhaustive]
    DocumentNotReady {
        /// The API's error message.
        message: String,
    },

    /// Any failure of [`translate_document`](crate::DeepLClient::translate_document),
    /// wrapping the cause. Carries the [`DocumentHandle`] once the
    /// document was uploaded, so the caller can poll or download again without
    /// uploading (and paying for) it again.
    #[error("document translation failed")]
    #[non_exhaustive]
    DocumentTranslation {
        /// The handle of the uploaded document, if the upload succeeded.
        handle: Option<DocumentHandle>,
        /// The cause.
        source: Box<Error>,
    },

    /// Any failure of
    /// [`import_translation_memory_from_filepath`](crate::DeepLClient::import_translation_memory_from_filepath)
    /// or
    /// [`export_translation_memory_to_filepath`](crate::DeepLClient::export_translation_memory_to_filepath),
    /// wrapping the cause. Carries the job ID once the job was created and the
    /// last job status fetched, so the caller can resume with
    /// [`wait_until_translation_memory_job_done`](crate::DeepLClient::wait_until_translation_memory_job_done).
    #[error("translation memory job failed")]
    #[non_exhaustive]
    TranslationMemoryJob {
        /// The ID of the import or export job, if it was created.
        job_id: Option<String>,
        /// The last job status fetched; `None` before the first status check.
        job: Option<Box<TranslationMemoryJob>>,
        /// The cause.
        source: Box<Error>,
    },

    /// Any failure of
    /// [`import_example_document_from_filepath`](crate::DeepLClient::import_example_document_from_filepath),
    /// wrapping the cause. Carries the job ID once the job was created and the
    /// last job status fetched, so the caller can resume with
    /// [`wait_until_example_document_job_done`](crate::DeepLClient::wait_until_example_document_job_done).
    #[error("example document job failed")]
    #[non_exhaustive]
    ExampleDocumentJob {
        /// The ID of the import job, if it was created.
        job_id: Option<String>,
        /// The last job status fetched; `None` before the first status check.
        job: Option<Box<ExampleDocumentJob>>,
        /// The cause.
        source: Box<Error>,
    },
}

fn connection_display(
    message: &str,
    source: &Option<Box<dyn std::error::Error + Send + Sync>>,
) -> String {
    match source {
        Some(_) => "connection failure".to_string(),
        None => format!("connection failure: {message}"),
    }
}

fn api_display(status: &Option<u16>, message: &str) -> String {
    match status {
        Some(status) => format!("DeepL API error (HTTP {status}): {message}"),
        None => format!("DeepL API error: {message}"),
    }
}

impl Error {
    pub(crate) fn argument(message: impl Into<String>) -> Self {
        Error::Argument {
            message: message.into(),
        }
    }

    pub(crate) fn io(source: std::io::Error) -> Self {
        Error::Io { source }
    }

    /// The HTTP status of the failed response, if there was one.
    #[must_use]
    pub fn status(&self) -> Option<u16> {
        match self {
            Error::Authorization { status, .. } => Some(*status),
            Error::NotFound { .. } => Some(404),
            Error::TooManyRequests { .. } => Some(429),
            Error::QuotaExceeded { .. } => Some(456),
            Error::Api { status, .. } => *status,
            Error::DocumentNotReady { .. } => Some(503),
            Error::DocumentTranslation { source, .. }
            | Error::TranslationMemoryJob { source, .. }
            | Error::ExampleDocumentJob { source, .. } => source.status(),
            _ => None,
        }
    }

    /// Whether repeating the call could succeed: HTTP 429, any 5xx, and
    /// transient network failures. Never for TLS errors or an error answer from
    /// a proxy. For calls that create a resource, a network failure counts only
    /// if the request was not sent, or if the response body was cut off.
    #[must_use]
    pub fn should_retry(&self) -> bool {
        match self {
            Error::TooManyRequests { .. } | Error::DocumentNotReady { .. } => true,
            Error::Api { should_retry, .. } | Error::Connection { should_retry, .. } => {
                *should_retry
            }
            Error::DocumentTranslation { source, .. }
            | Error::TranslationMemoryJob { source, .. }
            | Error::ExampleDocumentJob { source, .. } => source.should_retry(),
            _ => false,
        }
    }

    /// An error answer of a pre-signed storage URL: always [`Error::Api`] with
    /// the status, never a DeepL API variant such as [`Error::NotFound`].
    pub(crate) fn into_storage_error(self, action: &str) -> Self {
        let (status, message) = match self {
            Error::Authorization { status, message } => (status, message),
            Error::NotFound { message } => (404, message),
            Error::TooManyRequests { message } => (429, message),
            Error::QuotaExceeded { message } => (456, message),
            Error::Api {
                status: Some(status),
                message,
                ..
            } => (status, message),
            other => return other,
        };
        Error::Api {
            status: Some(status),
            message: format!("{action}: {message}"),
            should_retry: status == 429 || status >= 500,
        }
    }

    /// A successful response that does not match the documented shape. It
    /// carries no status: the response itself did not fail.
    pub(crate) fn parse(e: serde_json::Error) -> Self {
        Error::Api {
            status: None,
            message: format!("unexpected response: {e}"),
            should_retry: false,
        }
    }
}

/// Map a non-success HTTP status and its body to an [`Error`], keeping the API
/// message (`message` and `detail` of a JSON body, else the raw body).
/// `retry_5xx` is false for calls that create a resource: the server got the
/// request, so repeating it could create the resource twice.
pub(crate) fn from_response(status: u16, body: &[u8], retry_5xx: bool) -> Error {
    let message = truncate(api_message(body));
    match status {
        401 | 403 => Error::Authorization { status, message },
        404 => Error::NotFound { message },
        429 => Error::TooManyRequests { message },
        456 => Error::QuotaExceeded { message },
        _ => Error::Api {
            status: Some(status),
            message,
            should_retry: retry_5xx && status >= 500,
        },
    }
}

fn api_message(body: &[u8]) -> String {
    if let Ok(serde_json::Value::Object(obj)) = serde_json::from_slice(body) {
        let text = |key: &str| match obj.get(key) {
            Some(serde_json::Value::String(s)) => Some(s.clone()),
            Some(serde_json::Value::Null) | None => None,
            Some(other) => Some(other.to_string()),
        };
        match (text("message"), text("detail")) {
            (Some(m), Some(d)) => return format!("{m}, detail: {d}"),
            (Some(m), None) => return m,
            (None, Some(d)) => return d,
            (None, None) => {}
        }
    }
    String::from_utf8_lossy(body).into_owned()
}

fn truncate(message: String) -> String {
    if message.chars().count() <= MAX_ERROR_MESSAGE {
        return message;
    }
    let mut cut: String = message.chars().take(MAX_ERROR_MESSAGE).collect();
    cut.push('…');
    cut
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_message_and_detail() {
        let e = from_response(
            400,
            br#"{"message":"Bad request","detail":"Value for 'target_lang' not supported."}"#,
            true,
        );
        assert!(matches!(&e, Error::Api { message, .. }
            if message == "Bad request, detail: Value for 'target_lang' not supported."));
    }

    #[test]
    fn falls_back_to_the_raw_body() {
        let e = from_response(502, b"<html>bad gateway</html>", true);
        assert!(matches!(&e, Error::Api { message, should_retry: true, .. }
            if message == "<html>bad gateway</html>"));
    }

    #[test]
    fn truncates_long_messages() {
        let body = "x".repeat(2 * MAX_ERROR_MESSAGE);
        let e = from_response(400, body.as_bytes(), true);
        let Error::Api { message, .. } = e else {
            panic!("expected Api")
        };
        assert_eq!(message.chars().count(), MAX_ERROR_MESSAGE + 1);
    }
}
